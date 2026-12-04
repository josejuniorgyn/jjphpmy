//! Orquestrador de IA (docs/orquestrador.md): uma feature em vários projetos,
//! com fases Contratos → Specs → Planos → Build → Review → Sync e uma IA por
//! projeto em paralelo. Cada execução passa pelo motor `ia_run` (orientação
//! pelo stdin, Job Object, ponto de restauração, histórico).
//!
//! Regras: as fases de leitura rodam em "planejar" e quem grava os documentos
//! é o JJPHPMY, só em `{projeto}/specs/{feature}/{nome fixo}.md`; o branch só
//! é criado/trocado com a pasta limpa; commit e push só com o clique do
//! usuário, projeto por projeto, sem --force.

use crate::config::Config;
use crate::confgen::Layout;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use super::git::{self, Diff, Mudanca};
use super::ia_run::{self, Evento, Modo};

pub const FASES: [&str; 6] = ["contratos", "specs", "planos", "build", "review", "sync"];
/// Documentos que o JJPHPMY grava em `specs/{feature}/`.
pub const DOCUMENTOS: [&str; 6] = ["feature.md", "contratos.md", "spec.md", "plano.md", "review.md", "sync.md"];
const MAX_PROJETOS: usize = 8;
/// CLIs que conduzem features: têm o modo planejar (fases de documentos) e
/// modo de edição para o Build. Claude Code lê os outros projetos com
/// --add-dir; o Codex, pelo sandbox read-only (lê o disco, não grava).
/// As variantes com Ollama usam as mesmas CLIs com um modelo local.
pub const CLIS: [&str; 4] = ["claude", "codex", "claude-ollama", "codex-ollama"];
/// Contexto sem CLI: só pastas, git e o estado (ler, gravar, diff, commit).
const BASE: &str = "";
const MAX_FATIAS: usize = 12;
/// Diff mandado para a IA na Review.
const DIFF_REVIEW_MAX: usize = 300 * 1024;

/* ---------- Estado ---------- */

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Tarefa {
    /// "pendente", "rodando", "ok" ou "erro".
    pub status: String,
    pub run_id: Option<String>,
    /// Observação do usuário ao pedir "refazer".
    pub obs: Option<String>,
    pub inicio: Option<i64>,
    pub fim: Option<i64>,
    pub custo_usd: Option<f64>,
    pub erro: Option<String>,
}

impl Tarefa {
    fn pendente() -> Self {
        Tarefa { status: "pendente".into(), ..Default::default() }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Fatia {
    pub id: String,
    pub titulo: String,
    pub tarefa: Tarefa,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Entrega {
    /// Hash do commit feito pelo Sync (aprovado pelo usuário).
    pub commit: Option<String>,
    pub push: Option<String>,
    pub erro: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjetoFeature {
    pub pasta: String,
    pub principal: bool,
    pub branch: String,
    /// HEAD quando a feature foi criada.
    pub base: String,
    /// "contratos" (só no principal), "specs", "planos", "review".
    pub tarefas: std::collections::BTreeMap<String, Tarefa>,
    pub fatias: Vec<Fatia>,
    pub entrega: Entrega,
    /// Hash de .git/config e dos hooks ao criar a feature: commit e push são
    /// recusados se mudar (a IA pode ter alterado o .git durante o Build).
    pub git_assinatura: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TempoFase {
    pub fase: String,
    pub inicio: i64,
    pub fim: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Feature {
    pub id: String,
    pub nome: String,
    pub pedido: String,
    pub cli: String,
    /// Modo do Build: "editar" ou "comandos".
    pub modo_build: String,
    pub custo_max: Option<f64>,
    pub criada: i64,
    pub fase: String,
    /// "rodando", "aguardando" (aprovação), "pausada", "cancelada" ou "concluida".
    pub estado: String,
    pub aguardando_desde: Option<i64>,
    pub aviso: Option<String>,
    pub projetos: Vec<ProjetoFeature>,
    pub tempos: Vec<TempoFase>,
    pub custo_usd: f64,
    /// Modelo do Ollama (só nas CLIs "+ Ollama"), fixado ao criar a feature.
    pub modelo: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NovaFeature {
    pub nome: String,
    pub pedido: String,
    pub projetos: Vec<String>,
    pub principal: String,
    pub cli: String,
    pub modo_build: String,
    pub custo_max: Option<f64>,
    /// O usuário confirmou na tela (branch, documentos e o modo do Build).
    pub confirmado: bool,
    /// Modelo do Ollama escolhido na tela (CLIs "+ Ollama"); vazio = o de Configurações.
    pub modelo: Option<String>,
}

/* ---------- Contexto (dado pelo app; os testes trocam) ---------- */

/// O que o orquestrador precisa do app para rodar a CLI.
pub struct Contexto {
    pub cfg: Config,
    pub layout: Layout,
    pub www: PathBuf,
    pub git: PathBuf,
    pub exe: PathBuf,
    pub cli_nome: String,
    pub versao: Option<String>,
    pub env: Vec<(String, String)>,
    pub avisar: ia_run::Avisar,
    /// Avisa a tela que alguma feature mudou.
    pub mudou: Arc<dyn Fn() + Send + Sync>,
}

pub type Fabrica = Arc<dyn Fn(&str) -> Result<Contexto, String> + Send + Sync>;

fn fabrica() -> &'static Mutex<Option<Fabrica>> {
    static F: OnceLock<Mutex<Option<Fabrica>>> = OnceLock::new();
    F.get_or_init(Default::default)
}

pub fn configurar(f: Fabrica) {
    *trava(fabrica()) = Some(f);
}

fn contexto(cli: &str) -> Result<Contexto, String> {
    let f = trava(fabrica()).clone().ok_or("Orquestrador não configurado.")?;
    let ctx = f(cli)?;
    *trava(ultimo()) = Some((Layout { base: ctx.layout.base.clone() }, ctx.www.clone()));
    Ok(ctx)
}

/// Layout e www do último contexto montado: o fim de uma execução ainda
/// consegue registrar o erro se a CLI ou o git sumirem no meio.
fn ultimo() -> &'static Mutex<Option<(Layout, PathBuf)>> {
    static U: OnceLock<Mutex<Option<(Layout, PathBuf)>>> = OnceLock::new();
    U.get_or_init(Default::default)
}

fn trava<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Serializa leitura-alteração-gravação do estado das features.
fn lock() -> std::sync::MutexGuard<'static, ()> {
    static L: Mutex<()> = Mutex::new(());
    trava(&L)
}

/* ---------- Validação, arquivos e git ---------- */

pub fn valid_id(id: &str) -> Result<(), String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    if RE.get_or_init(|| Regex::new(r"^[a-z0-9][a-z0-9-]{0,59}$").unwrap()).is_match(id) {
        Ok(())
    } else {
        Err(format!("Identificador de feature inválido: {id}"))
    }
}

/// Nome da feature → id (minúsculas sem acento, hífens).
pub fn slug(nome: &str) -> String {
    let troca = |c: char| match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        c if c.is_ascii_alphanumeric() => c,
        _ => '-',
    };
    let s: String = nome.to_lowercase().chars().map(troca).collect();
    let s = s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    s.chars().take(60).collect::<String>().trim_end_matches('-').to_string()
}

fn dir_features(layout: &Layout) -> PathBuf {
    layout.dir(&["data", "painel", "orquestrador"])
}

fn arquivo(layout: &Layout, id: &str) -> PathBuf {
    dir_features(layout).join(id).join("feature.json")
}

pub fn carregar(layout: &Layout, id: &str) -> Result<Feature, String> {
    valid_id(id)?;
    let b = fs::read(arquivo(layout, id)).map_err(|_| format!("Feature não encontrada: {id}"))?;
    serde_json::from_slice(&b).map_err(|e| format!("feature.json inválido: {e}"))
}

fn salvar(layout: &Layout, f: &Feature) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(f).map_err(|e| e.to_string())?;
    super::write_atomic(&arquivo(layout, &f.id), &json)
}

pub fn lista(layout: &Layout) -> Vec<Feature> {
    let mut v: Vec<Feature> = fs::read_dir(dir_features(layout))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| fs::read(e.path().join("feature.json")).ok())
        .filter_map(|b| serde_json::from_slice(&b).ok())
        .collect();
    v.sort_by(|a, b| b.criada.cmp(&a.criada));
    v
}

fn dir_projeto(www: &Path, pasta: &str) -> Result<PathBuf, String> {
    let d = super::resolver(www, pasta, "")?;
    Ok(super::caminho_normal(&d))
}

/// Grava `{projeto}/specs/{id}/{nome}` (nome da lista fixa), sem seguir junções.
pub fn gravar_doc(www: &Path, pasta: &str, id: &str, nome: &str, texto: &str) -> Result<(), String> {
    valid_id(id)?;
    if !DOCUMENTOS.contains(&nome) {
        return Err(format!("Documento inválido: {nome}"));
    }
    let base = dir_projeto(www, pasta)?;
    let dir = base.join("specs").join(id);
    // Nada de criar pasta através de junção ou link (specs ou specs/{id}).
    for d in [base.join("specs"), dir.clone()] {
        if d.symlink_metadata().map(|m| m.file_type().is_symlink()).unwrap_or(false) {
            return Err(format!("{} é uma junção ou link: o documento não foi gravado.", d.display()));
        }
    }
    fs::create_dir_all(&dir).map_err(|e| format!("Não foi possível criar {}: {e}", dir.display()))?;
    let real = dir.canonicalize().map_err(|e| e.to_string())?;
    let base_real = base.canonicalize().map_err(|e| e.to_string())?;
    if !real.starts_with(&base_real) {
        return Err(format!("specs/{id} aponta para fora do projeto {pasta}."));
    }
    let alvo = dir.join(nome);
    if alvo.symlink_metadata().map(|m| m.file_type().is_symlink()).unwrap_or(false) {
        return Err(format!("specs/{id}/{nome} é um link: não foi gravado."));
    }
    super::write_atomic(&alvo, texto.as_bytes())
}

pub fn ler_doc(www: &Path, pasta: &str, id: &str, nome: &str) -> Option<String> {
    let base = dir_projeto(www, pasta).ok()?;
    fs::read_to_string(base.join("specs").join(id).join(nome)).ok()
}

fn g(git_exe: &Path, dir: &Path, args: &[&str]) -> Result<String, String> {
    git::run(git_exe, dir, args)
}

/// Pasta pronta para trocar de branch: git, sem alterações, sem rebase/merge.
fn conferir_projeto(git_exe: &Path, dir: &Path, pasta: &str) -> Result<String, String> {
    if !dir.join(".git").is_dir() {
        return Err(format!("{pasta}: não é um repositório git (com a pasta .git)."));
    }
    let gd = dir.join(".git");
    if ["rebase-merge", "rebase-apply", "MERGE_HEAD", "CHERRY_PICK_HEAD"].iter().any(|x| gd.join(x).exists()) {
        return Err(format!("{pasta}: há um rebase, merge ou cherry-pick em andamento."));
    }
    let st = g(git_exe, dir, &["status", "--porcelain"])?;
    if !st.trim().is_empty() {
        return Err(format!("{pasta}: tem alterações não commitadas. Faça commit ou guarde (stash) antes de criar a feature."));
    }
    let head = g(git_exe, dir, &["rev-parse", "--verify", "HEAD"]).map_err(|_| format!("{pasta}: o repositório ainda não tem commits."))?;
    let head = head.trim().to_string();
    git::valid_hash(&head)?;
    Ok(head)
}

/// Hash de .git/config, .git/info/attributes e dos hooks (sem os *.sample).
pub fn assinatura_git(dir: &Path) -> String {
    use sha2::{Digest, Sha256};
    let gd = dir.join(".git");
    let mut h = Sha256::new();
    for f in ["config", "info/attributes"] {
        h.update(f.as_bytes());
        h.update(fs::read(gd.join(f)).unwrap_or_default());
    }
    let mut hooks: Vec<PathBuf> = fs::read_dir(gd.join("hooks")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().map(|x| x != "sample").unwrap_or(true)).collect();
    hooks.sort();
    for p in hooks {
        h.update(p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default().as_bytes());
        h.update(fs::read(&p).unwrap_or_default());
    }
    format!("{:x}", h.finalize())
}

fn branch_atual(git_exe: &Path, dir: &Path) -> String {
    g(git_exe, dir, &["symbolic-ref", "--short", "HEAD"]).map(|b| b.trim().to_string()).unwrap_or_default()
}

/// O projeto continua no branch da feature e com o .git como no início?
fn conferir_entrega(git_exe: &Path, dir: &Path, p: &ProjetoFeature) -> Result<(), String> {
    let atual = branch_atual(git_exe, dir);
    if atual != p.branch {
        return Err(format!("{} está no branch \"{atual}\", não em {}. Volte para o branch da feature.", p.pasta, p.branch));
    }
    if !p.git_assinatura.is_empty() && assinatura_git(dir) != p.git_assinatura {
        return Err(format!(
            "A configuração do git de {} (.git/config, .git/info/attributes ou os hooks) mudou desde o início da feature. \
             Confira no terminal (git config --list --local e a pasta .git/hooks) e faça o commit/push por lá.",
            p.pasta
        ));
    }
    Ok(())
}

fn trocar_branch(git_exe: &Path, dir: &Path, branch: &str) -> Result<(), String> {
    git::valid_branch(branch)?;
    let existe = matches!(git::run_any(git_exe, dir, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")]), Ok((0, _)));
    if existe {
        g(git_exe, dir, &["switch", branch])?;
    } else {
        g(git_exe, dir, &["switch", "-c", branch])?;
    }
    Ok(())
}

/* ---------- Texto das fases ---------- */

/// Conteúdo entre `<!-- arquivo: {nome} -->` e `<!-- fim -->` (a última vez
/// que aparece). Sem marcador: o último bloco de texto da IA.
pub fn extrair_doc(textos: &[String], nome: &str) -> Option<String> {
    let tudo = textos.join("\n");
    let marca = format!("<!-- arquivo: {nome} -->");
    if let Some(i) = tudo.rfind(&marca) {
        let resto = &tudo[i + marca.len()..];
        let fim = resto.find("<!-- fim -->").unwrap_or(resto.len());
        let doc = resto[..fim].trim();
        return (!doc.is_empty()).then(|| format!("{doc}\n"));
    }
    textos.iter().rev().find(|t| !t.trim().is_empty()).map(|t| format!("{}\n", t.trim()))
}

/// Fatias "S1: título" do plano (até 12, sem repetir).
pub fn parse_fatias(plano: &str) -> Vec<(String, String)> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(?m)^\s*(?:[-*]\s*)?(?:\[[ xX]\]\s*)?(?:#+\s*)?\**(S\d{1,2})\**\s*[:.)\-–—]\s*(.+?)\s*$").unwrap());
    let mut v: Vec<(String, String)> = Vec::new();
    for c in re.captures_iter(plano) {
        let id = c[1].to_string();
        if !v.iter().any(|(x, _)| *x == id) {
            v.push((id, c[2].trim_matches('*').trim().to_string()));
        }
        if v.len() >= MAX_FATIAS {
            break;
        }
    }
    v
}

/// "RESUMO: alta=N media=N baixa=N" do review (None se não achar).
pub fn resumo_review(texto: &str) -> Option<(u32, u32, u32)> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(?i)RESUMO:\s*alta\s*=\s*(\d+)\s*m[eé]dia\s*=\s*(\d+)\s*baixa\s*=\s*(\d+)").unwrap());
    let c = re.captures_iter(texto).last()?;
    Some((c[1].parse().ok()?, c[2].parse().ok()?, c[3].parse().ok()?))
}

fn responda(nome: &str) -> String {
    format!(
        "\n\nNão altere nenhum arquivo nesta etapa: o JJPHPMY grava o documento. Responda SOMENTE com o documento em Markdown, \
         começando com a linha <!-- arquivo: {nome} --> e terminando com a linha <!-- fim -->."
    )
}

fn obs(t: &Tarefa) -> String {
    t.obs.as_ref().filter(|o| !o.trim().is_empty()).map(|o| format!("\n\nObservação do usuário para refazer esta etapa:\n{o}")).unwrap_or_default()
}

fn orientacao_contratos(f: &Feature, www: &Path, t: &Tarefa) -> String {
    let lista: Vec<String> = f
        .projetos
        .iter()
        .map(|p| {
            let d = dir_projeto(www, &p.pasta).map(|d| d.display().to_string()).unwrap_or_default();
            format!("- {} ({}){}", p.pasta, d, if p.principal { " — projeto principal, onde você está" } else { "" })
        })
        .collect();
    format!(
        "Você é o orquestrador da feature \"{}\", que envolve estes projetos:\n{}\n\nPedido do usuário:\n---\n{}\n---\n\n\
         Leia o código dos projetos (você tem acesso de leitura a todos) e defina os CONTRATOS entre eles para esta feature: \
         endpoints, métodos, payloads (JSON de exemplo), cabeçalhos, códigos de resposta, e quem produz e quem consome cada um. \
         Se algum projeto não troca nada com os outros, diga o que muda nele.{}{}",
        f.nome,
        lista.join("\n"),
        f.pedido,
        obs(t),
        responda("contratos.md")
    )
}

fn orientacao_spec(f: &Feature, p: &ProjetoFeature, t: &Tarefa) -> String {
    format!(
        "Feature \"{}\". Pedido do usuário:\n---\n{}\n---\n\nOs contratos entre os projetos estão em specs/{}/contratos.md deste projeto. \
         Leia o código deste projeto ({}) e escreva a SPEC do que muda NELE: contexto, requisitos numerados (REQ-1, REQ-2...) e \
         cenários Dado/Quando/Então, respeitando os contratos.{}{}",
        f.nome,
        f.pedido,
        f.id,
        p.pasta,
        obs(t),
        responda("spec.md")
    )
}

fn orientacao_plano(f: &Feature, p: &ProjetoFeature, t: &Tarefa) -> String {
    format!(
        "Feature \"{}\", projeto {}. Com base em specs/{}/spec.md e specs/{}/contratos.md deste projeto, escreva o PLANO de \
         implementação em fatias pequenas e testáveis (no máximo 8). Cada fatia começa numa linha própria no formato \
         \"- S1: título\" (S1, S2, S3...), seguida dos arquivos previstos e de como testar.{}{}",
        f.nome,
        p.pasta,
        f.id,
        f.id,
        obs(t),
        responda("plano.md")
    )
}

fn orientacao_fatia(f: &Feature, fatia: &Fatia) -> String {
    let testes = if f.modo_build == "comandos" { " Rode os testes relevantes antes de terminar." } else { "" };
    format!(
        "Implemente SOMENTE a fatia {} ({}) do plano em specs/{}/plano.md deste projeto, seguindo specs/{}/spec.md e \
         specs/{}/contratos.md.{} Não faça commit nem push. Não altere os arquivos de specs/{}/. Ao terminar, resuma em poucas \
         linhas o que mudou.{}",
        fatia.id,
        fatia.titulo,
        f.id,
        f.id,
        f.id,
        testes,
        f.id,
        obs(&fatia.tarefa)
    )
}

fn orientacao_review(f: &Feature, p: &ProjetoFeature, diff: &str, t: &Tarefa) -> String {
    format!(
        "Revise as alterações do projeto {} para a feature \"{}\", em relação a specs/{}/spec.md e specs/{}/contratos.md. \
         Diff desde o início da feature:\n```diff\n{}\n```\n\nListe os problemas reais em seções ## ALTA, ## MÉDIA e ## BAIXA \
         (arquivo, linha e o que corrigir) e termine com a linha \"RESUMO: alta=N media=N baixa=N\".{}{}",
        p.pasta,
        f.nome,
        f.id,
        f.id,
        diff,
        obs(t),
        responda("review.md")
    )
}

fn orientacao_correcao(f: &Feature, p: &ProjetoFeature, t: &Tarefa) -> String {
    let testes = if f.modo_build == "comandos" { " Rode os testes relevantes antes de terminar." } else { "" };
    format!(
        "Corrija os problemas apontados em specs/{}/review.md deste projeto ({}), começando pelos de gravidade ALTA e depois os \
         de MÉDIA, sempre seguindo specs/{}/spec.md e specs/{}/contratos.md.{} Não faça commit nem push. Não altere os arquivos \
         de specs/{}/. Ao terminar, resuma em poucas linhas o que corrigiu e o que ficou de fora (e por quê).{}",
        f.id,
        p.pasta,
        f.id,
        f.id,
        testes,
        f.id,
        obs(t)
    )
}

/// Árvore com o estado atual do projeto (commitado + alterado + novo).
fn arvore_atual(ctx: &Contexto, dir: &Path, id: &str) -> Result<String, String> {
    // Um índice por chamada: a tela e o motor podem pedir ao mesmo tempo.
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let idx = dir_features(&ctx.layout).join(id).join(format!("atual-{}-{}.index", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    ia_run::snapshot(&ctx.git, dir, &idx)
}

/// Diff do projeto desde o commit base (para a Review e o Monitor).
fn diff_desde_base(ctx: &Contexto, dir: &Path, f: &Feature, p: &ProjetoFeature) -> Result<String, String> {
    let atual = arvore_atual(ctx, dir, &f.id)?;
    let excluir = format!(":(exclude)specs/{}", f.id);
    let env_l = ia_run::env_leitura(dir);
    let env_r: Vec<(&str, &std::ffi::OsStr)> = env_l.iter().map(|(k, v)| (*k, v.as_os_str())).collect();
    let mut d = match git::run_with(&ctx.git, dir, &["diff", "--no-color", "--no-ext-diff", "--no-textconv", "--no-renames", &p.base, &atual, "--", ".", &excluir], &env_r, None, Duration::from_secs(60))? {
        (0, out) => out,
        (c, _) => return Err(format!("git diff terminou com código {c}.")),
    };
    if d.len() > DIFF_REVIEW_MAX {
        let mut corte = DIFF_REVIEW_MAX;
        while !d.is_char_boundary(corte) {
            corte -= 1;
        }
        d.truncate(corte);
        d.push_str("\n... (diff cortado: grande demais)\n");
    }
    Ok(d)
}

/* ---------- Criação ---------- */

pub fn criar(nova: NovaFeature) -> Result<Feature, String> {
    let id = slug(&nova.nome);
    valid_id(&id).map_err(|_| "Dê um nome à feature (letras ou números).".to_string())?;
    if nova.pedido.trim().is_empty() || nova.pedido.len() > 50_000 {
        return Err("Descreva a feature (até 50 mil caracteres).".into());
    }
    if nova.projetos.is_empty() || nova.projetos.len() > MAX_PROJETOS {
        return Err(format!("Escolha de 1 a {MAX_PROJETOS} projetos."));
    }
    if !nova.projetos.contains(&nova.principal) {
        return Err("O projeto principal precisa estar na lista.".into());
    }
    if !CLIS.contains(&nova.cli.as_str()) {
        return Err("Escolha o Claude Code ou o Codex CLI (com ou sem Ollama): são as CLIs com modo planejar e modo de edição.".into());
    }
    if !["editar", "comandos"].contains(&nova.modo_build.as_str()) {
        return Err("Modo do Build inválido.".into());
    }
    if !nova.confirmado {
        return Err("Confirme a criação da feature na tela.".into());
    }
    let ctx = contexto(&nova.cli)?;
    // Variante com Ollama: o modelo fica fixo na feature (mudar Configurações
    // depois não troca o modelo no meio das fases).
    let modelo = if crate::ollama::e_variante(&nova.cli) {
        let m = nova.modelo.as_deref().map(str::trim).filter(|m| !m.is_empty()).unwrap_or(ctx.cfg.settings.ollama_modelo.trim()).to_string();
        if m.is_empty() {
            return Err("Escolha o modelo do Ollama para a feature.".into());
        }
        if !crate::ollama::valid_modelo(&m) {
            return Err(format!("Nome de modelo do Ollama inválido: {m}"));
        }
        Some(m)
    } else {
        None
    };
    let modos = ia_run::modos(&ctx.cfg, &nova.cli);
    let modo = if nova.modo_build == "comandos" { Modo::Comandos } else { Modo::Editar };
    if !modos.contains(&Modo::Planejar) || !modos.contains(&modo) {
        return Err(format!("{} não tem o modo \"{}\" para o Build.", ctx.cli_nome, if modo == Modo::Comandos { "editar e rodar comandos" } else { "só editar" }));
    }
    let _l = lock();
    if arquivo(&ctx.layout, &id).exists() {
        return Err(format!("Já existe uma feature \"{id}\". Use outro nome."));
    }
    // Confere todos antes de mexer em qualquer branch.
    let branch = format!("feature/{id}");
    let mut projetos = Vec::new();
    let mut vistos = std::collections::HashSet::new();
    for pasta in &nova.projetos {
        if !vistos.insert(pasta.to_lowercase()) {
            return Err(format!("Projeto repetido: {pasta}"));
        }
        let dir = dir_projeto(&ctx.www, pasta)?;
        let base = conferir_projeto(&ctx.git, &dir, pasta)?;
        let mut tarefas = std::collections::BTreeMap::new();
        for t in ["specs", "planos", "review"] {
            tarefas.insert(t.to_string(), Tarefa::pendente());
        }
        if *pasta == nova.principal {
            tarefas.insert("contratos".into(), Tarefa::pendente());
        }
        projetos.push((dir, ProjetoFeature { pasta: pasta.clone(), principal: *pasta == nova.principal, branch: branch.clone(), base, tarefas, ..Default::default() }));
    }
    // Troca o branch de todos; se um falhar, os anteriores voltam ao branch de antes.
    let mut trocados: Vec<(PathBuf, String)> = Vec::new();
    for (dir, p) in &mut projetos {
        let antes = branch_atual(&ctx.git, dir);
        if let Err(e) = trocar_branch(&ctx.git, dir, &branch) {
            for (d, b) in &trocados {
                let _ = g(&ctx.git, d, &["switch", b]);
            }
            return Err(format!("{}: não foi possível criar/trocar o branch {branch}: {e}", p.pasta));
        }
        trocados.push((dir.clone(), antes));
        // A base é o HEAD do branch da feature (se ele já existia, não é o de antes).
        p.base = g(&ctx.git, dir, &["rev-parse", "--verify", "HEAD"])?.trim().to_string();
        p.git_assinatura = assinatura_git(dir);
    }
    let agora = super::now();
    let f = Feature {
        id: id.clone(),
        nome: nova.nome.trim().into(),
        pedido: nova.pedido.clone(),
        cli: nova.cli.clone(),
        modo_build: nova.modo_build.clone(),
        custo_max: nova.custo_max.filter(|c| *c > 0.0),
        criada: agora,
        fase: "contratos".into(),
        estado: "rodando".into(),
        projetos: projetos.into_iter().map(|(_, p)| p).collect(),
        tempos: vec![TempoFase { fase: "contratos".into(), inicio: agora, fim: None }],
        modelo,
        ..Default::default()
    };
    let doc = format!(
        "# {}\n\nFeature conduzida pelo orquestrador do JJPHPMY.\n\n- Branch: `{}`\n- Projetos: {}\n\n## Pedido\n\n{}\n",
        f.nome,
        branch,
        f.projetos.iter().map(|p| if p.principal { format!("{} (principal)", p.pasta) } else { p.pasta.clone() }).collect::<Vec<_>>().join(", "),
        f.pedido
    );
    for p in &f.projetos {
        gravar_doc(&ctx.www, &p.pasta, &id, "feature.md", &doc)?;
    }
    salvar(&ctx.layout, &f)?;
    drop(_l);
    (ctx.mudou)();
    avancar(&id);
    Ok(f)
}

/* ---------- Motor das fases ---------- */

/// Tarefa da fase atual: (pasta, chave) onde chave é a fase ou "build:S1".
#[derive(Debug, Clone, PartialEq)]
struct Proxima {
    pasta: String,
    chave: String,
}

fn tarefa_mut<'a>(p: &'a mut ProjetoFeature, chave: &str) -> Option<&'a mut Tarefa> {
    match chave.strip_prefix("build:") {
        Some(s) => p.fatias.iter_mut().find(|x| x.id == s).map(|x| &mut x.tarefa),
        None => p.tarefas.get_mut(chave),
    }
}

/// O que pode começar agora na fase atual (Build: a próxima fatia de cada
/// projeto, uma por vez).
fn proximas(f: &Feature) -> Vec<Proxima> {
    let mut v = Vec::new();
    for p in &f.projetos {
        if f.fase == "build" {
            if p.fatias.iter().any(|x| x.tarefa.status == "rodando" || x.tarefa.status == "erro") {
                continue;
            }
            if let Some(x) = p.fatias.iter().find(|x| x.tarefa.status == "pendente") {
                v.push(Proxima { pasta: p.pasta.clone(), chave: format!("build:{}", x.id) });
            }
        } else {
            // "Corrigir com IA": a correção roda antes da nova review do projeto.
            if f.fase == "review" {
                match p.tarefas.get("correcao").map(|t| t.status.as_str()) {
                    Some("pendente") => {
                        v.push(Proxima { pasta: p.pasta.clone(), chave: "correcao".into() });
                        continue;
                    }
                    Some("rodando") | Some("erro") => continue,
                    _ => {}
                }
            }
            if let Some(t) = p.tarefas.get(&f.fase) {
                if t.status == "pendente" {
                    v.push(Proxima { pasta: p.pasta.clone(), chave: f.fase.clone() });
                }
            }
        }
    }
    v
}

/// Todas as tarefas da fase atual terminaram? (ok, com erro)
fn fase_terminou(f: &Feature) -> (bool, Vec<String>) {
    let mut erros = Vec::new();
    let mut aberta = false;
    for p in &f.projetos {
        let ts: Vec<(&str, &Tarefa)> = if f.fase == "build" {
            p.fatias.iter().map(|x| (x.id.as_str(), &x.tarefa)).collect()
        } else {
            let mut v: Vec<(&str, &Tarefa)> = Vec::new();
            if f.fase == "review" {
                if let Some(c) = p.tarefas.get("correcao") {
                    v.push(("correcao", c));
                }
            }
            v.extend(p.tarefas.get(&f.fase).map(|t| (f.fase.as_str(), t)));
            v
        };
        // Build (e correção): um erro para o projeto; o que vem depois fica pendente.
        let parou = (f.fase == "build" || f.fase == "review") && ts.iter().any(|(_, t)| t.status == "erro");
        for (nome, t) in ts {
            match t.status.as_str() {
                "erro" => erros.push(format!("{} ({nome}): {}", p.pasta, t.erro.clone().unwrap_or_default())),
                "pendente" if parou => {}
                "pendente" | "rodando" => aberta = true,
                _ => {}
            }
        }
    }
    (!aberta, erros)
}

fn proxima_fase(fase: &str) -> Option<&'static str> {
    let i = FASES.iter().position(|x| *x == fase)?;
    FASES.get(i + 1).copied()
}

fn entrar_na_fase(f: &mut Feature, fase: &str) {
    let agora = super::now();
    if let Some(t) = f.tempos.iter_mut().rev().find(|t| t.fim.is_none()) {
        t.fim = Some(agora);
    }
    f.fase = fase.into();
    f.estado = "rodando".into();
    f.aguardando_desde = None;
    f.aviso = None;
    f.tempos.push(TempoFase { fase: fase.into(), inicio: agora, fim: None });
}

fn aguardar(f: &mut Feature, aviso: Option<String>) {
    f.estado = "aguardando".into();
    f.aguardando_desde = Some(super::now());
    f.aviso = aviso;
}

/// Começa o que der na feature e avança de fase quando cabe. Seguro chamar
/// a qualquer momento (o fim de cada execução chama de novo).
pub fn avancar(id: &str) {
    let Ok(base) = contexto(BASE) else { return };
    let Ok(f) = carregar(&base.layout, id) else { return };
    // O Sync não roda IA: segue mesmo se a CLI tiver sumido.
    if f.fase == "sync" {
        let _ = passo(&base, id);
        (base.mudou)();
        return;
    }
    let ctx = match contexto(&f.cli) {
        Ok(c) => c,
        Err(e) => {
            // A CLI da feature sumiu (desinstalada ou fora do PATH): pausa com o motivo.
            if f.estado == "rodando" {
                let _l = lock();
                if let Ok(mut g) = carregar(&base.layout, id) {
                    g.estado = "pausada".into();
                    g.aviso = Some(format!("Pausada: {e}"));
                    let _ = salvar(&base.layout, &g);
                }
                (base.mudou)();
            }
            return;
        }
    };
    let _ = passo(&ctx, id);
    (ctx.mudou)();
}

/// Avança todas as features rodando (chamado quando uma execução termina e
/// libera vaga no limite de execuções).
pub fn avancar_todas() {
    let Ok(ctx) = contexto(BASE) else { return };
    for f in lista(&ctx.layout).into_iter().filter(|f| f.estado == "rodando") {
        avancar(&f.id);
    }
}

fn passo(ctx: &Contexto, id: &str) -> Result<(), String> {
    loop {
        let l = lock();
        let mut f = carregar(&ctx.layout, id)?;
        if f.estado != "rodando" {
            return Ok(());
        }
        if f.fase == "sync" {
            drop(l);
            return sync(ctx, id);
        }
        // Limite de custo: não começa nada novo depois de passar.
        if let Some(max) = f.custo_max.filter(|m| f.custo_usd > *m) {
            f.estado = "pausada".into();
            f.aviso = Some(format!("Pausada: o custo (US$ {:.2}) passou do limite de US$ {max:.2}. Aumente o limite (botão \"Limite de custo\") e retome.", f.custo_usd));
            salvar(&ctx.layout, &f)?;
            return Ok(());
        }
        // Começa o que estiver pendente (o limite de execuções pode adiar).
        let mut iniciou = false;
        for prox in proximas(&f) {
            match iniciar_tarefa(ctx, &mut f, &prox) {
                Ok(true) => iniciou = true,
                Ok(false) => break, // limite de execuções: tenta de novo quando uma terminar
                Err(e) => {
                    if let Some(t) = f.projetos.iter_mut().find(|p| p.pasta == prox.pasta).and_then(|p| tarefa_mut(p, &prox.chave)) {
                        t.status = "erro".into();
                        t.erro = Some(e);
                        t.fim = Some(super::now());
                    }
                }
            }
        }
        let (terminou, erros) = fase_terminou(&f);
        let mut continuar = false;
        let mut notificar = None;
        if terminou {
            if !erros.is_empty() {
                let aviso = format!("A fase {} terminou com erro: {}. Refaça os projetos com erro ou aprove para seguir mesmo assim.", f.fase, erros.join("; "));
                aguardar(&mut f, Some(aviso));
                notificar = Some(format!("Feature \"{}\": a fase {} terminou com erro. Confira no Monitor de IA.", f.nome, f.fase));
            } else if ["contratos", "specs", "planos"].contains(&f.fase.as_str()) {
                aguardar(&mut f, None);
                notificar = Some(format!("Feature \"{}\": {} prontos, esperando a sua aprovação.", f.nome, f.fase));
            } else if let Some(prox) = proxima_fase(&f.fase) {
                entrar_na_fase(&mut f, prox);
                continuar = true;
            }
        }
        salvar(&ctx.layout, &f)?;
        drop(l);
        if let Some(texto) = notificar {
            (ctx.avisar)(ia_run::Aviso::Feature { texto });
        }
        if !continuar || iniciou && f.fase != "sync" {
            return Ok(());
        }
    }
}

/// Começa uma tarefa. `Ok(false)` = limite de execuções (fica pendente).
fn iniciar_tarefa(ctx: &Contexto, f: &mut Feature, prox: &Proxima) -> Result<bool, String> {
    let p = f.projetos.iter().find(|p| p.pasta == prox.pasta).cloned().ok_or("Projeto sumiu da feature.")?;
    let dir = dir_projeto(&ctx.www, &p.pasta)?;
    // Quem edita (Build e correção) só trabalha no branch da feature.
    if prox.chave.starts_with("build:") || prox.chave == "correcao" {
        let atual = branch_atual(&ctx.git, &dir);
        if atual != p.branch {
            return Err(format!("{} está no branch \"{atual}\", não em {}: volte para o branch da feature e refaça.", p.pasta, p.branch));
        }
    }
    let t = tarefa_mut(&mut p.clone(), &prox.chave).cloned().unwrap_or_default();
    let (orientacao, modo, extras, continuar) = match prox.chave.as_str() {
        "contratos" => {
            // Claude: --add-dir dá acesso de leitura; Codex: o sandbox read-only já lê o disco.
            let extras = if crate::ollama::base(&f.cli) == "claude" {
                f.projetos.iter().filter(|x| !x.principal).filter_map(|x| dir_projeto(&ctx.www, &x.pasta).ok()).collect()
            } else {
                vec![]
            };
            (orientacao_contratos(f, &ctx.www, &t), Modo::Planejar, extras, false)
        }
        "specs" => (orientacao_spec(f, &p, &t), Modo::Planejar, vec![], false),
        "planos" => (orientacao_plano(f, &p, &t), Modo::Planejar, vec![], false),
        "review" => {
            let diff = diff_desde_base(ctx, &dir, f, &p)?;
            (orientacao_review(f, &p, &diff, &t), Modo::Planejar, vec![], false)
        }
        "correcao" => {
            let modo = if f.modo_build == "comandos" { Modo::Comandos } else { Modo::Editar };
            (orientacao_correcao(f, &p, &t), modo, vec![], false)
        }
        c if c.starts_with("build:") => {
            let fatia = p.fatias.iter().find(|x| format!("build:{}", x.id) == c).ok_or("Fatia não encontrada.")?;
            let modo = if f.modo_build == "comandos" { Modo::Comandos } else { Modo::Editar };
            // A partir da segunda fatia, continua a conversa (a IA lembra o que fez).
            let primeira = p.fatias.first().map(|x| x.id == fatia.id).unwrap_or(true);
            (orientacao_fatia(f, fatia), modo, vec![], !primeira)
        }
        _ => return Err("Tarefa desconhecida.".into()),
    };
    let pedido = ia_run::Pedido {
        pasta: p.pasta.clone(),
        dir,
        cli: f.cli.clone(),
        cli_nome: ctx.cli_nome.clone(),
        versao: ctx.versao.clone(),
        exe: ctx.exe.clone(),
        modo,
        orientacao,
        continuar,
        git: Some(ctx.git.clone()),
        env: ctx.env.clone(),
        max_execucoes: ctx.cfg.settings.ia_max_execucoes as usize,
        timeout: Duration::from_secs(u64::from(ctx.cfg.settings.ia_timeout_min.max(1)) * 60),
        extras,
        modelo: f.modelo.clone(),
    };
    // A confirmação do modo "comandos" foi dada ao criar a feature.
    let run_id = match ia_run::iniciar(&ctx.cfg, &ctx.layout, pedido, true, ctx.avisar.clone()) {
        Ok(r) => r,
        Err(e) if e.contains("execuções de IA ao mesmo tempo") || e.contains("Já há uma IA trabalhando") => return Ok(false),
        Err(e) => return Err(e),
    };
    if let Some(t) = f.projetos.iter_mut().find(|x| x.pasta == p.pasta).and_then(|x| tarefa_mut(x, &prox.chave)) {
        t.status = "rodando".into();
        t.run_id = Some(run_id.clone());
        t.inicio = Some(super::now());
        t.fim = None;
        t.erro = None;
    }
    // Junta os textos e, no fim, conclui a tarefa (numa thread: o canal roda no envio dos eventos).
    let (id, pasta, chave, run) = (f.id.clone(), p.pasta.clone(), prox.chave.clone(), run_id.clone());
    let textos = Arc::new(Mutex::new(Vec::<String>::new()));
    let mut feito = false;
    ia_run::anexar(
        &run_id,
        Box::new(move |lote| {
            for ev in lote {
                match ev {
                    Evento::Texto { texto } => trava(&textos).push(texto),
                    Evento::Fim { status, custo_usd, .. } if !feito => {
                        feito = true;
                        let (id, pasta, chave, run, t) = (id.clone(), pasta.clone(), chave.clone(), run.clone(), trava(&textos).clone());
                        std::thread::spawn(move || concluir(&id, &pasta, &chave, &run, &status, custo_usd, t));
                    }
                    _ => {}
                }
            }
            true
        }),
    )
    .map_err(|e| {
        // A IA já começou: sem o canal ninguém concluiria a tarefa, então para a execução.
        let _ = ia_run::parar(&run_id);
        format!("não foi possível acompanhar a execução: {e}")
    })?;
    Ok(true)
}

/// Fim de uma execução: grava o documento da fase e segue.
fn concluir(id: &str, pasta: &str, chave: &str, run_id: &str, status: &str, custo: Option<f64>, textos: Vec<String>) {
    let ctx = match contexto(BASE) {
        Ok(c) => c,
        Err(e) => {
            // Sem contexto (CLI ou git não encontrados agora): a tarefa vira erro em vez de ficar "rodando".
            let Some((layout, _)) = trava(ultimo()).as_ref().map(|(l, w)| (Layout { base: l.base.clone() }, w.clone())) else { return };
            let _l = lock();
            if let Ok(mut f) = carregar(&layout, id) {
                if let Some(t) = f.projetos.iter_mut().find(|p| p.pasta == pasta).and_then(|p| tarefa_mut(p, chave)).filter(|t| t.run_id.as_deref() == Some(run_id)) {
                    t.status = "erro".into();
                    t.erro = Some(format!("não foi possível concluir: {e}"));
                    t.fim = Some(super::now());
                }
                let _ = salvar(&layout, &f);
            }
            return;
        }
    };
    {
        let _l = lock();
        let Ok(mut f) = carregar(&ctx.layout, id) else { return };
        // Uma execução antiga (pausada e já substituída por Retomar/Refazer) não mexe na tarefa nova.
        let atual = f.projetos.iter_mut().find(|p| p.pasta == pasta).and_then(|p| tarefa_mut(p, chave)).map(|t| t.run_id.as_deref() == Some(run_id) && t.status == "rodando");
        if atual != Some(true) {
            f.custo_usd += custo.unwrap_or(0.0);
            let _ = salvar(&ctx.layout, &f);
            return;
        }
        let mut erro = (status != "ok").then(|| format!("a execução terminou com status \"{status}\""));
        let doc = match chave {
            "contratos" => Some("contratos.md"),
            "specs" => Some("spec.md"),
            "planos" => Some("plano.md"),
            "review" => Some("review.md"),
            _ => None,
        };
        let mut fatias = None;
        if erro.is_none() {
            if let Some(nome) = doc {
                match extrair_doc(&textos, nome) {
                    None => erro = Some(format!("a IA não devolveu o {nome}")),
                    Some(texto) => {
                        let alvos: Vec<String> = if chave == "contratos" { f.projetos.iter().map(|p| p.pasta.clone()).collect() } else { vec![pasta.to_string()] };
                        for a in alvos {
                            if let Err(e) = gravar_doc(&ctx.www, &a, id, nome, &texto) {
                                erro = Some(e);
                            }
                        }
                        if chave == "planos" {
                            let v = parse_fatias(&texto);
                            if v.is_empty() {
                                erro = Some("o plano não tem fatias no formato \"- S1: título\"".into());
                            }
                            fatias = Some(v);
                        }
                    }
                }
            }
        }
        f.custo_usd += custo.unwrap_or(0.0);
        if let Some(p) = f.projetos.iter_mut().find(|p| p.pasta == pasta) {
            if let Some(v) = fatias.filter(|v| !v.is_empty()) {
                p.fatias = v.into_iter().map(|(id, titulo)| Fatia { id, titulo, tarefa: Tarefa::pendente() }).collect();
            }
            if let Some(t) = tarefa_mut(p, chave) {
                t.status = if erro.is_some() { "erro".into() } else { "ok".into() };
                t.erro = erro;
                t.fim = Some(super::now());
                t.custo_usd = custo;
            }
        }
        if let Some(max) = f.custo_max.filter(|m| f.custo_usd > *m && f.estado == "rodando") {
            f.estado = "pausada".into();
            f.aviso = Some(format!("Pausada: o custo (US$ {:.2}) passou do limite de US$ {max:.2}. Aumente o limite (botão \"Limite de custo\") e retome.", f.custo_usd));
            parar_execucoes(&f);
        }
        let _ = salvar(&ctx.layout, &f);
    }
    (ctx.mudou)();
    avancar_todas();
}

fn parar_execucoes(f: &Feature) {
    for p in &f.projetos {
        let runs = p.tarefas.values().chain(p.fatias.iter().map(|x| &x.tarefa));
        for t in runs.filter(|t| t.status == "rodando") {
            if let Some(r) = &t.run_id {
                let _ = ia_run::parar(r);
            }
        }
    }
}

/* ---------- Sync ---------- */

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pendencia {
    pub pasta: String,
    pub texto: String,
}

fn sync(ctx: &Contexto, id: &str) -> Result<(), String> {
    let _l = lock();
    let mut f = carregar(&ctx.layout, id)?;
    // Pausada ou cancelada entre o passo e aqui (ou outro Sync já terminou): nada a fazer.
    if f.estado != "rodando" || f.fase != "sync" {
        return Ok(());
    }
    let mut pend: Vec<Pendencia> = Vec::new();
    let contratos: Vec<Option<String>> = f.projetos.iter().map(|p| ler_doc(&ctx.www, &p.pasta, id, "contratos.md")).collect();
    let referencia = contratos.iter().flatten().next().cloned();
    let mut resumo = format!("# Sync: {}\n\nBranch `feature/{}`. O commit e o push são aprovados por você, projeto por projeto, no Monitor de IA.\n\n", f.nome, id);
    resumo.push_str("| Projeto | Fatias | Review (alta/média/baixa) | Alterações |\n|---|---|---|---|\n");
    for (i, p) in f.projetos.iter().enumerate() {
        if contratos[i].is_none() {
            pend.push(Pendencia { pasta: p.pasta.clone(), texto: "sem contratos.md".into() });
        } else if contratos[i] != referencia {
            pend.push(Pendencia { pasta: p.pasta.clone(), texto: "contratos.md diferente dos outros projetos".into() });
        }
        let feitas = p.fatias.iter().filter(|x| x.tarefa.status == "ok").count();
        if feitas < p.fatias.len() {
            pend.push(Pendencia { pasta: p.pasta.clone(), texto: format!("{} de {} fatias terminadas", feitas, p.fatias.len()) });
        }
        let rev = ler_doc(&ctx.www, &p.pasta, id, "review.md").and_then(|t| resumo_review(&t));
        match rev {
            Some((a, _, _)) if a > 0 => pend.push(Pendencia { pasta: p.pasta.clone(), texto: format!("{a} problema(s) de gravidade alta no review") }),
            None => pend.push(Pendencia { pasta: p.pasta.clone(), texto: "review sem o RESUMO".into() }),
            _ => {}
        }
        // Sem os documentos da própria feature (specs/{id}/).
        let docs = format!("specs/{id}/");
        let n = dir_projeto(&ctx.www, &p.pasta).and_then(|d| alteracoes(ctx, &d, &f, p)).map(|v| v.iter().filter(|m| !m.caminho.starts_with(&docs)).count()).unwrap_or(0);
        let r = rev.map(|(a, m, b)| format!("{a}/{m}/{b}")).unwrap_or_else(|| "-".into());
        resumo.push_str(&format!("| {} | {}/{} | {} | {} arquivo(s) |\n", p.pasta, feitas, p.fatias.len(), r, n));
    }
    if pend.is_empty() {
        resumo.push_str("\nNenhuma pendência.\n");
    } else {
        resumo.push_str("\n## Pendências\n\n");
        for x in &pend {
            resumo.push_str(&format!("- {}: {}\n", x.pasta, x.texto));
        }
    }
    let falha = f.projetos.iter().find_map(|p| gravar_doc(&ctx.www, &p.pasta, id, "sync.md", &resumo).err().map(|e| format!("O Sync não conseguiu gravar o sync.md em {}: {e}", p.pasta)));
    if let Some(aviso) = falha {
        aguardar(&mut f, Some(aviso));
        return salvar(&ctx.layout, &f);
    }
    if let Some(t) = f.tempos.iter_mut().rev().find(|t| t.fim.is_none()) {
        t.fim = Some(super::now());
    }
    f.estado = "concluida".into();
    f.aguardando_desde = Some(super::now());
    f.aviso = (!pend.is_empty()).then(|| format!("Sync encontrou {} pendência(s): veja o sync.md. Commit e push continuam disponíveis.", pend.len()));
    salvar(&ctx.layout, &f)?;
    let texto = if pend.is_empty() {
        format!("Feature \"{}\" concluída: confira e faça o commit e o push no Monitor de IA.", f.nome)
    } else {
        format!("Feature \"{}\" concluída com {} pendência(s): veja o sync.md.", f.nome, pend.len())
    };
    (ctx.avisar)(ia_run::Aviso::Feature { texto });
    Ok(())
}

/* ---------- Ações do usuário ---------- */

fn com_feature<T>(id: &str, mudar: impl FnOnce(&Contexto, &mut Feature) -> Result<T, String>) -> Result<T, String> {
    let ctx = contexto(BASE)?;
    let r = {
        let _l = lock();
        let mut f = carregar(&ctx.layout, id)?;
        let r = mudar(&ctx, &mut f)?;
        salvar(&ctx.layout, &f)?;
        r
    };
    (ctx.mudou)();
    Ok(r)
}

/// Aprova a fase que espera e passa para a próxima.
pub fn aprovar(id: &str, confirmado: bool) -> Result<(), String> {
    com_feature(id, |ctx, f| {
        if f.estado != "aguardando" {
            return Err("Esta feature não está esperando aprovação.".into());
        }
        if f.fase == "contratos" && !f.projetos.iter().any(|p| p.tarefas.get("contratos").is_some_and(|t| t.status == "ok")) {
            return Err("Os contratos não foram gerados: refaça a fase no projeto principal.".into());
        }
        // Aprovar os planos libera o Build: no modo "comandos", com confirmação (o plano vem da IA).
        if f.fase == "planos" && f.modo_build == "comandos" && !confirmado {
            return Err("Confirme o Build no modo \"editar e rodar comandos\".".into());
        }
        // As fatias vêm do plano.md atual: edições do usuário antes de aprovar valem.
        if f.fase == "planos" {
            for p in &mut f.projetos {
                let Some(texto) = ler_doc(&ctx.www, &p.pasta, &f.id, "plano.md") else { continue };
                let v = parse_fatias(&texto);
                if v.is_empty() {
                    return Err(format!("O plano.md de {} não tem fatias no formato \"- S1: título\".", p.pasta));
                }
                let atuais: Vec<(String, String)> = p.fatias.iter().map(|x| (x.id.clone(), x.titulo.clone())).collect();
                if v != atuais {
                    p.fatias = v.into_iter().map(|(id, titulo)| Fatia { id, titulo, tarefa: Tarefa::pendente() }).collect();
                }
            }
        }
        let prox = proxima_fase(&f.fase).ok_or("Não há próxima fase.")?;
        entrar_na_fase(f, prox);
        Ok(())
    })?;
    avancar(id);
    Ok(())
}

/// Refaz a fase atual de um projeto (com uma observação). No Build, refaz a fatia com erro.
pub fn refazer(id: &str, pasta: &str, observacao: &str) -> Result<(), String> {
    com_feature(id, |_, f| {
        if !["aguardando", "pausada"].contains(&f.estado.as_str()) {
            return Err("Espere a fase terminar (ou pause) para refazer.".into());
        }
        if f.estado == "pausada" {
            reset_interrompidas(f);
        }
        let fase = f.fase.clone();
        // Na review, uma correção com erro é refeita junto (senão a fase não anda).
        if fase == "review" {
            if let Some(c) = f.projetos.iter_mut().find(|p| p.pasta == pasta).and_then(|p| p.tarefas.get_mut("correcao")).filter(|c| c.status == "erro") {
                *c = Tarefa { obs: c.obs.clone(), ..Tarefa::pendente() };
            }
        }
        let p = f.projetos.iter_mut().find(|p| p.pasta == pasta).ok_or("Projeto não está na feature.")?;
        let t = if fase == "build" {
            p.fatias.iter_mut().find(|x| x.tarefa.status == "erro").map(|x| &mut x.tarefa).ok_or("Nenhuma fatia com erro neste projeto.")?
        } else {
            p.tarefas.get_mut(&fase).ok_or("Este projeto não tem esta fase.")?
        };
        *t = Tarefa { obs: Some(observacao.chars().take(5000).collect()), ..Tarefa::pendente() };
        if fase == "planos" {
            p.fatias.clear();
        }
        f.estado = "rodando".into();
        f.aviso = None;
        f.aguardando_desde = None;
        Ok(())
    })?;
    avancar(id);
    Ok(())
}

/// "Corrigir com IA": uma execução no modo do Build com o review.md como
/// orientação; depois, nova review do projeto e novo Sync.
pub fn corrigir(id: &str, pasta: &str, observacao: &str) -> Result<(), String> {
    com_feature(id, |ctx, f| {
        let pode = f.estado == "concluida" || (f.estado == "aguardando" && (f.fase == "review" || f.fase == "sync"));
        if !pode {
            return Err("Corrigir com IA fica disponível depois da review.".into());
        }
        if ia_run::ocupada(pasta) {
            return Err("Há uma IA trabalhando neste projeto.".into());
        }
        if ler_doc(&ctx.www, pasta, id, "review.md").is_none() {
            return Err("Este projeto ainda não tem review.md.".into());
        }
        let p = f.projetos.iter_mut().find(|p| p.pasta == pasta).ok_or("Projeto não está na feature.")?;
        p.tarefas.insert("correcao".into(), Tarefa { obs: Some(observacao.chars().take(5000).collect()), ..Tarefa::pendente() });
        p.tarefas.insert("review".into(), Tarefa::pendente());
        // A correção gera alterações novas: commit e push ficam disponíveis de novo.
        p.entrega = Entrega::default();
        entrar_na_fase(f, "review");
        Ok(())
    })?;
    avancar(id);
    Ok(())
}

pub fn pausar(id: &str) -> Result<(), String> {
    com_feature(id, |_, f| {
        if f.estado != "rodando" {
            return Err("A feature não está rodando.".into());
        }
        parar_execucoes(f);
        f.estado = "pausada".into();
        f.aviso = Some("Pausada pelo usuário.".into());
        Ok(())
    })
}

pub fn retomar(id: &str) -> Result<(), String> {
    com_feature(id, |_, f| {
        if f.estado != "pausada" {
            return Err("A feature não está pausada.".into());
        }
        reset_interrompidas(f);
        f.estado = "rodando".into();
        f.aviso = None;
        Ok(())
    })?;
    avancar(id);
    Ok(())
}

/// Tarefas interrompidas (rodando sem execução viva, ou paradas) voltam para a fila.
fn reset_interrompidas(f: &mut Feature) {
    let ativas: Vec<String> = ia_run::ativas().into_iter().map(|a| a.run_id).collect();
    for p in &mut f.projetos {
        for t in p.tarefas.values_mut().chain(p.fatias.iter_mut().map(|x| &mut x.tarefa)) {
            let viva = t.run_id.as_ref().map(|r| ativas.contains(r)).unwrap_or(false);
            if t.status == "rodando" && !viva || t.status == "erro" && t.erro.as_deref().unwrap_or("").contains("parado") {
                *t = Tarefa { obs: t.obs.clone(), ..Tarefa::pendente() };
            }
        }
    }
}

/// Muda o limite de custo (None = sem limite).
pub fn definir_custo_max(id: &str, valor: Option<f64>) -> Result<(), String> {
    com_feature(id, |_, f| {
        f.custo_max = valor.filter(|v| v.is_finite() && *v > 0.0);
        if f.estado == "pausada" && f.aviso.as_deref().unwrap_or("").contains("custo") {
            f.aviso = Some("Limite de custo alterado: clique em Retomar.".into());
        }
        Ok(())
    })
}

pub fn cancelar(id: &str) -> Result<(), String> {
    com_feature(id, |_, f| {
        parar_execucoes(f);
        f.estado = "cancelada".into();
        f.aviso = Some("Cancelada. Os arquivos ficam; o Desfazer de cada execução continua no histórico da aba IA.".into());
        if let Some(t) = f.tempos.iter_mut().rev().find(|t| t.fim.is_none()) {
            t.fim = Some(super::now());
        }
        Ok(())
    })
}

/// Ao abrir o app: execuções interrompidas pelo fechamento deixam a feature pausada.
pub fn recuperar(layout: &Layout) {
    let ativas: Vec<String> = ia_run::ativas().into_iter().map(|a| a.run_id).collect();
    let _l = lock();
    for mut f in lista(layout).into_iter().filter(|f| f.estado == "rodando") {
        let presa = f.projetos.iter().any(|p| {
            p.tarefas.values().chain(p.fatias.iter().map(|x| &x.tarefa)).any(|t| t.status == "rodando" && !t.run_id.as_ref().is_some_and(|r| ativas.contains(r)))
        });
        if presa {
            f.estado = "pausada".into();
            f.aviso = Some("O JJPHPMY foi fechado durante a execução. Clique em Retomar para continuar.".into());
            let _ = salvar(layout, &f);
        }
    }
}

/* ---------- Alterações, commit e push ---------- */

/// Arquivos mudados desde o commit base (sem os documentos da feature).
fn alteracoes(ctx: &Contexto, dir: &Path, f: &Feature, p: &ProjetoFeature) -> Result<Vec<Mudanca>, String> {
    let atual = arvore_atual(ctx, dir, &f.id)?;
    Ok(ia_run::mudancas(&ctx.git, dir, &p.base, &atual)?)
}

pub fn alteracoes_projeto(id: &str, pasta: &str) -> Result<Vec<Mudanca>, String> {
    let ctx = contexto(BASE)?;
    let f = carregar(&ctx.layout, id)?;
    let p = f.projetos.iter().find(|p| p.pasta == pasta).ok_or("Projeto não está na feature.")?;
    let dir = dir_projeto(&ctx.www, pasta)?;
    alteracoes(&ctx, &dir, &f, p)
}

pub fn diff_projeto(id: &str, pasta: &str, caminho: &str, revelar: bool) -> Result<Diff, String> {
    let ctx = contexto(BASE)?;
    let f = carregar(&ctx.layout, id)?;
    let p = f.projetos.iter().find(|p| p.pasta == pasta).ok_or("Projeto não está na feature.")?;
    let dir = dir_projeto(&ctx.www, pasta)?;
    let atual = arvore_atual(&ctx, &dir, id)?;
    ia_run::diff(&ctx.git, &dir, &p.base, &atual, caminho, revelar)
}

/// Mensagem de commit proposta para um projeto (o usuário pode editar).
pub fn mensagem_proposta(f: &Feature, p: &ProjetoFeature) -> String {
    let mut m = format!("{}: {}\n\n", f.nome, p.pasta);
    for x in &p.fatias {
        m.push_str(&format!("- {}: {}\n", x.id, x.titulo));
    }
    m.push_str(&format!("\nFeature conduzida pelo orquestrador do JJPHPMY (specs/{}/).\n", f.id));
    m
}

/// Lê a feature e o projeto (sem segurar o lock durante o git).
fn projeto_para_entrega(id: &str, pasta: &str) -> Result<(Contexto, PathBuf, ProjetoFeature), String> {
    let ctx = contexto(BASE)?;
    let f = carregar(&ctx.layout, id)?;
    let p = f.projetos.iter().find(|p| p.pasta == pasta).cloned().ok_or("Projeto não está na feature.")?;
    let dir = dir_projeto(&ctx.www, pasta)?;
    Ok((ctx, dir, p))
}

/// Grava o resultado da entrega (commit, push ou erro) no estado da feature.
fn registrar_entrega(ctx: &Contexto, id: &str, pasta: &str, mudar: impl FnOnce(&mut Entrega)) -> Result<(), String> {
    {
        let _l = lock();
        let mut f = carregar(&ctx.layout, id)?;
        if let Some(p) = f.projetos.iter_mut().find(|p| p.pasta == pasta) {
            mudar(&mut p.entrega);
        }
        salvar(&ctx.layout, &f)?;
    }
    (ctx.mudou)();
    Ok(())
}

/// Commit aprovado pelo usuário: `git add -A` e `git commit -F -` (mensagem pelo stdin).
pub fn commit(id: &str, pasta: &str, mensagem: &str) -> Result<String, String> {
    if mensagem.trim().is_empty() || mensagem.len() > 20_000 {
        return Err("Escreva a mensagem do commit.".into());
    }
    let (ctx, dir, p) = projeto_para_entrega(id, pasta)?;
    if ia_run::ocupada(pasta) {
        return Err("Há uma IA trabalhando neste projeto.".into());
    }
    let r = (|| {
        conferir_entrega(&ctx.git, &dir, &p)?;
        g(&ctx.git, &dir, &["add", "-A"])?;
        let (codigo, _) = git::run_with(&ctx.git, &dir, &["commit", "-F", "-"], &[], Some(mensagem.as_bytes().to_vec()), Duration::from_secs(120))?;
        if codigo != 0 {
            return Err("git commit falhou: nada para commitar, um hook do projeto recusou ou falta user.name/user.email (confira no terminal).".to_string());
        }
        Ok(g(&ctx.git, &dir, &["rev-parse", "HEAD"])?.trim().to_string())
    })();
    match r {
        Ok(hash) => {
            registrar_entrega(&ctx, id, pasta, |e| *e = Entrega { commit: Some(hash.clone()), push: None, erro: None })?;
            Ok(hash)
        }
        Err(e) => {
            let _ = registrar_entrega(&ctx, id, pasta, |x| x.erro = Some(e.clone()));
            Err(e)
        }
    }
}

/// Push aprovado pelo usuário: `git push -u origin feature/{id}` (sem --force),
/// só com a pasta limpa e o commit da entrega no topo do branch.
pub fn push(id: &str, pasta: &str) -> Result<String, String> {
    let (ctx, dir, p) = projeto_para_entrega(id, pasta)?;
    let Some(commit) = p.entrega.commit.clone() else {
        return Err("Faça o commit antes do push.".into());
    };
    let r = (|| {
        conferir_entrega(&ctx.git, &dir, &p)?;
        if !g(&ctx.git, &dir, &["status", "--porcelain"])?.trim().is_empty() {
            return Err(format!("{pasta} tem alterações sem commit: faça o commit antes do push."));
        }
        if g(&ctx.git, &dir, &["rev-parse", "HEAD"])?.trim() != commit {
            return Err(format!("O topo do branch de {pasta} não é o commit da entrega: confira no terminal."));
        }
        let remotos = g(&ctx.git, &dir, &["remote"])?;
        if !remotos.lines().any(|r| r.trim() == "origin") {
            return Err(format!("{pasta} não tem o remoto \"origin\"."));
        }
        git::valid_branch(&p.branch)?;
        let destino = format!("refs/heads/{0}:refs/heads/{0}", p.branch);
        let (codigo, _) = git::run_with(&ctx.git, &dir, &["push", "-u", "origin", &destino], &[], None, Duration::from_secs(180))?;
        if codigo != 0 {
            return Err(format!("git push falhou (código {codigo}). Confira o acesso ao remoto no terminal."));
        }
        Ok(format!("Enviado para origin/{}", p.branch))
    })();
    match r {
        Ok(msg) => {
            let m = msg.clone();
            registrar_entrega(&ctx, id, pasta, |e| {
                e.push = Some(m);
                e.erro = None;
            })?;
            Ok(msg)
        }
        Err(e) => {
            let _ = registrar_entrega(&ctx, id, pasta, |x| x.erro = Some(e.clone()));
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_and_id() {
        assert_eq!(slug("Assign por estado do Workflow!"), "assign-por-estado-do-workflow");
        assert_eq!(slug("  Ação  Social  "), "acao-social");
        assert!(valid_id("assign-x").is_ok());
        for bad in ["", "-a", "A", "a/b", "a..b", "a b", &"x".repeat(61)] {
            assert!(valid_id(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn extracts_documents_between_markers() {
        let t = vec!["Vou ler.".to_string(), "<!-- arquivo: spec.md -->\n# Spec\nREQ-1\n<!-- fim -->\nPronto.".to_string()];
        assert_eq!(extrair_doc(&t, "spec.md").unwrap(), "# Spec\nREQ-1\n");
        // Sem marcador: o último texto.
        assert_eq!(extrair_doc(&["a".into(), "# Plano".into()], "plano.md").unwrap(), "# Plano\n");
        assert!(extrair_doc(&[], "plano.md").is_none());
    }

    #[test]
    fn parses_slices_and_review_summary() {
        let plano = "# Plano\n\n- S1: Criar o endpoint\n  arquivos: a.cs\n- [ ] **S2**: Validar o payload\n### S3 - Testes\n- S1: repetida\n";
        assert_eq!(
            parse_fatias(plano),
            vec![("S1".into(), "Criar o endpoint".into()), ("S2".into(), "Validar o payload".into()), ("S3".into(), "Testes".into())]
        );
        assert_eq!(resumo_review("## ALTA\n- x\nRESUMO: alta=1 media=2 baixa=0"), Some((1, 2, 0)));
        assert_eq!(resumo_review("RESUMO: Alta=0 Média=0 Baixa=3"), Some((0, 0, 3)));
        assert!(resumo_review("sem resumo").is_none());
    }

    #[test]
    fn phase_bookkeeping() {
        let mut f = Feature { fase: "build".into(), estado: "rodando".into(), ..Default::default() };
        let mut p = ProjetoFeature { pasta: "a".into(), ..Default::default() };
        p.fatias = vec![
            Fatia { id: "S1".into(), titulo: "x".into(), tarefa: Tarefa { status: "ok".into(), ..Default::default() } },
            Fatia { id: "S2".into(), titulo: "y".into(), tarefa: Tarefa::pendente() },
            Fatia { id: "S3".into(), titulo: "z".into(), tarefa: Tarefa::pendente() },
        ];
        f.projetos.push(p.clone());
        // Uma fatia por vez em cada projeto.
        assert_eq!(proximas(&f), vec![Proxima { pasta: "a".into(), chave: "build:S2".into() }]);
        assert!(!fase_terminou(&f).0);
        // Erro numa fatia para o projeto: as seguintes não contam como abertas.
        f.projetos[0].fatias[1].tarefa.status = "erro".into();
        assert!(proximas(&f).is_empty());
        let (fim, erros) = fase_terminou(&f);
        assert!(fim && erros.len() == 1);
        // Correção: roda antes da nova review e segura a fase até terminar.
        let mut g = Feature { fase: "review".into(), ..Default::default() };
        let mut q = ProjetoFeature { pasta: "b".into(), ..Default::default() };
        q.tarefas.insert("review".into(), Tarefa::pendente());
        q.tarefas.insert("correcao".into(), Tarefa::pendente());
        g.projetos.push(q);
        assert_eq!(proximas(&g), vec![Proxima { pasta: "b".into(), chave: "correcao".into() }]);
        g.projetos[0].tarefas.get_mut("correcao").unwrap().status = "rodando".into();
        assert!(proximas(&g).is_empty() && !fase_terminou(&g).0);
        g.projetos[0].tarefas.get_mut("correcao").unwrap().status = "ok".into();
        assert_eq!(proximas(&g), vec![Proxima { pasta: "b".into(), chave: "review".into() }]);
        assert_eq!(proxima_fase("planos"), Some("build"));
        assert_eq!(proxima_fase("sync"), None);
    }
}

#[cfg(all(test, windows))]
mod tests_real_codex {
    use super::*;
    use std::process::Command;
    use std::time::Instant;

    fn g(git: &Path, dir: &Path, args: &[&str]) {
        let out = Command::new(git).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).current_dir(dir).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    /// Feature com o Codex (CLI falsa no formato --json): Build só no modo comandos.
    #[test]
    #[ignore]
    fn live_orquestrador_codex() {
        let git = git::find(&crate::config::Config::load()).expect("git");
        let base = std::env::temp_dir().join(format!("jjphpmy-orq-codex-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let www = base.join("www");
        for p in ["meucliente_front", "meucliente_back"] {
            let d = www.join(p);
            fs::create_dir_all(&d).unwrap();
            g(&git, &d, &["init", "-q", "-b", "main"]);
            fs::write(d.join("index.php"), "<?php\n").unwrap();
            g(&git, &d, &["add", "-A"]);
            g(&git, &d, &["commit", "-qm", "inicial"]);
        }
        let fake = base.join("codex falso.cmd");
        let ps1 = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/painel/ia/codex-falso.ps1");
        fs::write(&fake, format!("@powershell -NoProfile -ExecutionPolicy Bypass -File \"{}\"\r\n", ps1.display())).unwrap();
        let layout = Layout { base: base.join("jj") };
        let mut cfg = Config::default();
        cfg.settings.document_root = www.display().to_string();
        let (git2, www2, fake2, base2) = (git.clone(), www.clone(), fake.clone(), base.clone());
        configurar(Arc::new(move |cli| {
            Ok(Contexto {
                cfg: cfg.clone(),
                layout: Layout { base: base2.join("jj") },
                www: www2.clone(),
                git: git2.clone(),
                exe: fake2.clone(),
                cli_nome: if cli.is_empty() { String::new() } else { "Codex falso".into() },
                versao: None,
                env: vec![],
                avisar: Arc::new(|_| {}),
                mudou: Arc::new(|| {}),
            })
        }));
        let nova = |modo: &str| NovaFeature {
            nome: "Teste Codex".into(),
            pedido: "Criar o endpoint.".into(),
            projetos: vec!["meucliente_front".into(), "meucliente_back".into()],
            principal: "meucliente_back".into(),
            cli: "codex".into(),
            modo_build: modo.into(),
            custo_max: None,
            confirmado: true,
            modelo: None,
        };
        // O Codex não tem o modo "só editar" (o sandbox de escrita também roda comandos).
        assert!(criar(nova("editar")).unwrap_err().contains("só editar"));
        let id = criar(nova("comandos")).unwrap().id;
        let esperar = |cond: &dyn Fn(&Feature) -> bool| {
            let comeco = Instant::now();
            loop {
                let f = carregar(&layout, &id).unwrap();
                if cond(&f) {
                    return f;
                }
                assert!(comeco.elapsed() < Duration::from_secs(180), "{f:#?}");
                std::thread::sleep(Duration::from_millis(200));
            }
        };
        for fase in ["contratos", "specs", "planos"] {
            let f = esperar(&|f| f.estado == "aguardando" && f.fase == fase);
            assert!(f.aviso.is_none(), "{:?}", f.aviso);
            // Planos no modo comandos: aprovar exige confirmação.
            if fase == "planos" {
                assert!(aprovar(&id, false).unwrap_err().contains("Confirme"));
            }
            aprovar(&id, true).unwrap();
        }
        let f = esperar(&|f| f.estado == "concluida");
        assert!(f.aviso.is_none(), "{:?}", f.aviso);
        assert!(www.join("meucliente_front").join("feito-S2.txt").exists());
        assert!(ler_doc(&www, "meucliente_front", &id, "contratos.md").unwrap().contains("PATCH"));
        let _ = fs::remove_dir_all(&base);
    }
}

#[cfg(all(test, windows))]
mod tests_real {
    use super::*;
    use std::process::Command;
    use std::time::Instant;

    fn g(git: &Path, dir: &Path, args: &[&str]) -> String {
        let out = Command::new(git).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).current_dir(dir).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn esperar(layout: &Layout, id: &str, cond: impl Fn(&Feature) -> bool, o_que: &str) -> Feature {
        let comeco = Instant::now();
        loop {
            let f = carregar(layout, id).unwrap();
            if cond(&f) {
                return f;
            }
            assert!(comeco.elapsed() < Duration::from_secs(180), "esperando {o_que}: {f:#?}");
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// Feature inteira com uma CLI falsa (PowerShell) em dois repositórios git
    /// temporários, com commit e push aprovados para um remoto local.
    #[test]
    #[ignore]
    fn live_orquestrador() {
        let git = git::find(&crate::config::Config::load()).expect("git");
        let base = std::env::temp_dir().join(format!("jjphpmy-orq-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let www = base.join("www");
        for p in ["meucliente_api", "meucliente_bff"] {
            let d = www.join(p);
            fs::create_dir_all(&d).unwrap();
            g(&git, &d, &["init", "-q", "-b", "main"]);
            fs::write(d.join("index.php"), "<?php\n").unwrap();
            g(&git, &d, &["add", "-A"]);
            g(&git, &d, &["commit", "-qm", "inicial"]);
        }
        let remoto = base.join("remoto.git");
        fs::create_dir_all(&remoto).unwrap();
        g(&git, &remoto, &["init", "-q", "--bare"]);
        g(&git, &www.join("meucliente_api"), &["remote", "add", "origin", &remoto.display().to_string()]);

        let fake = base.join("claude falso.cmd");
        let ps1 = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/painel/ia/claude-falso.ps1");
        fs::write(&fake, format!("@powershell -NoProfile -ExecutionPolicy Bypass -File \"{}\"\r\n", ps1.display())).unwrap();
        let layout = Layout { base: base.join("jj") };
        let mut cfg = Config::default();
        cfg.settings.document_root = www.display().to_string();
        cfg.settings.ia_max_execucoes = 3;
        let (git2, www2, fake2, base2) = (git.clone(), www.clone(), fake.clone(), base.clone());
        configurar(Arc::new(move |_| {
            Ok(Contexto {
                cfg: cfg.clone(),
                layout: Layout { base: base2.join("jj") },
                www: www2.clone(),
                git: git2.clone(),
                exe: fake2.clone(),
                cli_nome: "Claude falso".into(),
                versao: None,
                env: vec![],
                avisar: Arc::new(|_| {}),
                mudou: Arc::new(|| {}),
            })
        }));

        // Pasta com alteração: a feature não é criada (nunca descarta trabalho).
        fs::write(www.join("meucliente_bff").join("sujo.txt"), "x").unwrap();
        let nova = || NovaFeature {
            nome: "Teste Orquestrador".into(),
            pedido: "Criar o endpoint de exemplo.".into(),
            projetos: vec!["meucliente_api".into(), "meucliente_bff".into()],
            principal: "meucliente_api".into(),
            cli: "claude".into(),
            modo_build: "editar".into(),
            custo_max: None,
            confirmado: true,
            modelo: None,
        };
        assert!(criar(NovaFeature { confirmado: false, ..nova() }).unwrap_err().contains("Confirme"));
        assert!(criar(nova()).unwrap_err().contains("alterações não commitadas"));
        fs::remove_file(www.join("meucliente_bff").join("sujo.txt")).unwrap();

        let f = criar(nova()).unwrap();
        let id = f.id.clone();
        assert_eq!(id, "teste-orquestrador");
        for p in ["meucliente_api", "meucliente_bff"] {
            assert_eq!(g(&git, &www.join(p), &["symbolic-ref", "--short", "HEAD"]).trim(), "feature/teste-orquestrador");
        }

        // Contratos → aguardando; gravado nos dois projetos.
        let f = esperar(&layout, &id, |f| f.estado == "aguardando", "contratos");
        assert_eq!(f.fase, "contratos");
        for p in ["meucliente_api", "meucliente_bff"] {
            assert!(ler_doc(&www, p, &id, "contratos.md").unwrap().contains("PATCH /v1/exemplo"));
        }
        assert!(aprovar(&id, false).is_ok());
        let f = esperar(&layout, &id, |f| f.estado == "aguardando" && f.fase == "specs", "specs");
        assert!(ler_doc(&www, "meucliente_bff", &id, "spec.md").unwrap().contains("REQ-1"));
        assert!(f.projetos.iter().all(|p| p.tarefas["specs"].status == "ok"));
        aprovar(&id, false).unwrap();
        let f = esperar(&layout, &id, |f| f.estado == "aguardando" && f.fase == "planos", "planos");
        assert!(f.projetos.iter().all(|p| p.fatias.len() == 2));
        // O usuário edita o plano.md do BFF antes de aprovar: valem as fatias novas.
        gravar_doc(&www, "meucliente_bff", &id, "plano.md", "# Plano\n\n- S1: Criar o arquivo\n- S2: Ajustar o arquivo\n- S3: Mais uma\n").unwrap();
        aprovar(&id, false).unwrap();
        assert_eq!(carregar(&layout, &id).unwrap().projetos[1].fatias.len(), 3);

        // Build (2 fatias por projeto), Review e Sync seguem sozinhos.
        let f = esperar(&layout, &id, |f| f.estado == "concluida", "build, review e sync");
        assert!(f.aviso.is_none(), "{:?}", f.aviso);
        assert!(www.join("meucliente_bff").join("feito-S3.txt").exists());
        for p in ["meucliente_api", "meucliente_bff"] {
            assert!(www.join(p).join("feito-S1.txt").exists() && www.join(p).join("feito-S2.txt").exists());
            assert!(ler_doc(&www, p, &id, "review.md").unwrap().contains("RESUMO"));
            assert!(ler_doc(&www, p, &id, "sync.md").unwrap().contains("Nenhuma pendência"));
        }
        assert!(f.custo_usd > 0.0);
        let alt = alteracoes_projeto(&id, "meucliente_api").unwrap();
        assert!(alt.iter().any(|m| m.caminho == "feito-S1.txt" && m.status == "A"), "{alt:?}");
        assert!(diff_projeto(&id, "meucliente_api", "feito-S2.txt", false).unwrap().texto.contains("+ok S2"));

        // Corrigir com IA: correção no projeto, nova review e novo Sync.
        corrigir(&id, "meucliente_api", "Foque no que é alto.").unwrap();
        let f = esperar(&layout, &id, |f| f.estado == "concluida" && f.projetos[0].tarefas.get("correcao").is_some_and(|t| t.status == "ok"), "correção e nova review");
        assert!(www.join("meucliente_api").join("corrigido.txt").exists());
        assert_eq!(f.projetos[0].tarefas["review"].status, "ok");
        assert!(f.projetos[1].tarefas.get("correcao").is_none());
        assert!(corrigir(&id, "meucliente_bff", "").is_ok());
        let f = esperar(&layout, &id, |f| f.estado == "concluida" && f.projetos[1].tarefas.get("correcao").is_some_and(|t| t.status == "ok"), "segunda correção");

        // A IA (ou alguém) mexe no .git/config: commit recusado até conferir.
        let cfg_git = www.join("meucliente_bff").join(".git").join("config");
        let original = fs::read_to_string(&cfg_git).unwrap();
        fs::write(&cfg_git, format!("{original}[core]\n\thooksPath = C:/fora\n")).unwrap();
        assert!(commit(&id, "meucliente_bff", "x").unwrap_err().contains("configuração do git"));
        fs::write(&cfg_git, original).unwrap();

        // Commit e push aprovados (push só no projeto com remoto).
        assert!(push(&id, "meucliente_api").unwrap_err().contains("commit antes"));
        let msg = mensagem_proposta(&carregar(&layout, &id).unwrap(), &f.projetos[0]);
        let hash = commit(&id, "meucliente_api", &msg).unwrap();
        assert_eq!(g(&git, &www.join("meucliente_api"), &["status", "--porcelain"]).trim(), "");
        assert!(push(&id, "meucliente_api").unwrap().contains("feature/teste-orquestrador"));
        assert_eq!(g(&git, &remoto, &["rev-parse", "refs/heads/feature/teste-orquestrador"]).trim(), hash);
        commit(&id, "meucliente_bff", "Feature de teste").unwrap();
        assert!(push(&id, "meucliente_bff").unwrap_err().contains("origin"));
        let f = carregar(&layout, &id).unwrap();
        assert!(f.projetos[0].entrega.push.is_some() && f.projetos[1].entrega.commit.is_some());
        let _ = fs::remove_dir_all(&base);
    }
}
