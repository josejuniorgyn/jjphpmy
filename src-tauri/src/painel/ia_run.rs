//! IA nível 2: roda uma CLI de IA em segundo plano na pasta do projeto, com a
//! orientação pelo stdin, a saída em eventos (adaptadores por CLI), ponto de
//! restauração pelo git (índice temporário) e histórico fora do projeto.
//!
//! Regras (especificação, seção 15): só a partir do app; a orientação nunca
//! entra numa linha de comando; cada modo usa as opções que a CLI garante
//! (conferidas no `--help`), e uma CLI sem o modo não aparece nele; o JJPHPMY
//! nunca faz commit.

use crate::config::Config;
use crate::confgen::Layout;
use crate::installer::hidden;
use crate::services::Job;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::git::{self, Diff, Mudanca};

/// Execuções guardadas por projeto (as mais antigas e os logs delas saem).
const RETENCAO: usize = 100;
/// Tempo para o snapshot do git (`add -A` num projeto grande).
const GIT_SNAPSHOT: Duration = Duration::from_secs(120);
/// Linhas de stderr guardadas para mostrar se a CLI falhar.
const STDERR_MAX: usize = 200;
/// Tamanho máximo de uma linha da saída (o excedente é descartado).
const LINHA_MAX: usize = 1024 * 1024;
/// Eventos guardados na memória por execução (o resto fica só no log).
const EVENTOS_MAX: usize = 20_000;
/// Tamanho máximo do log de uma execução.
const LOG_MAX: u64 = 50 * 1024 * 1024;
/// Execuções terminadas mantidas na memória (para reabrir a saída).
const TERMINADAS_MAX: usize = 10;

/* ---------- Modos e argumentos por CLI ---------- */

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Modo {
    /// Lê e responde, não altera nada.
    Planejar,
    /// Edita arquivos do projeto, não roda comandos.
    Editar,
    /// Edita e roda comandos (testes, artisan, npm): confirma a cada envio.
    Comandos,
}

impl Modo {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "planejar" => Ok(Modo::Planejar),
            "editar" => Ok(Modo::Editar),
            "comandos" => Ok(Modo::Comandos),
            _ => Err(format!("Modo desconhecido: {s}")),
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Modo::Planejar => "planejar",
            Modo::Editar => "editar",
            Modo::Comandos => "comandos",
        }
    }
    pub fn edita(self) -> bool {
        self != Modo::Planejar
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Formato {
    ClaudeStream,
    CodexJson,
    Texto,
}

/// Modos que a CLI garante. Personalizada com `args_auto`: só "comandos",
/// porque o JJPHPMY não sabe o que ela permite (nunca simular um modo).
pub fn modos(cfg: &Config, cli_id: &str) -> Vec<Modo> {
    // "Claude Code + Ollama" e "Codex + Ollama" têm os modos da CLI base.
    match crate::ollama::base(cli_id) {
        "claude" => vec![Modo::Planejar, Modo::Editar, Modo::Comandos],
        // O sandbox workspace-write do Codex também roda comandos: sem "Editar".
        "codex" => vec![Modo::Planejar, Modo::Comandos],
        _ => match cfg.ia_personalizadas.iter().find(|p| p.id == cli_id) {
            Some(p) if p.args_auto.is_some() => vec![Modo::Comandos],
            _ => vec![],
        },
    }
}

/// Sessão informada pela CLI (UUID), a única coisa variável nos argumentos.
pub fn valid_sessao(s: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[0-9a-fA-F]{8}(-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}$").unwrap()).is_match(s)
}

/// Argumentos da execução (a orientação vai pelo stdin). Conferidos no
/// `--help`: Claude Code 2.1.330/2.1.332 e Codex CLI 0.172.0.
#[cfg(test)]
pub fn argumentos(cfg: &Config, cli_id: &str, modo: Modo, sessao: Option<&str>) -> Result<(Vec<String>, Formato), String> {
    argumentos_com(cfg, cli_id, modo, sessao, &[])
}

/// Como [`argumentos`], com pastas extras que a CLI pode ler (`--add-dir` do
/// Claude Code; o orquestrador usa nos contratos entre projetos).
pub fn argumentos_com(cfg: &Config, cli_id: &str, modo: Modo, sessao: Option<&str>, extras: &[PathBuf]) -> Result<(Vec<String>, Formato), String> {
    let base = crate::ollama::base(cli_id);
    if !extras.is_empty() && base != "claude" {
        return Err("Só o Claude Code lê outras pastas (--add-dir).".into());
    }
    // Modelo do Ollama nas variantes (vazio nas outras CLIs).
    let modelo = crate::ollama::args(cfg, cli_id)?;
    if !modos(cfg, cli_id).contains(&modo) {
        return Err(format!("A CLI {cli_id} não tem o modo \"{}\".", modo.id()));
    }
    if let Some(s) = sessao {
        if !valid_sessao(s) {
            return Err("Sessão anterior inválida.".into());
        }
    }
    let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    Ok(match base {
        "claude" => {
            // -p lê a orientação do stdin; --permission-prompts none: o que
            // pediria permissão é negado (ninguém responde em segundo plano).
            let mut a = v(&["-p", "--output-format", "stream-json", "--verbose", "--permission-prompts", "none"]);
            a.extend(match modo {
                Modo::Planejar => v(&["--permission-mode", "plan"]),
                // --restricted tira Bash, PowerShell e as outras ferramentas que rodam código.
                Modo::Editar => v(&["--permission-mode", "acceptEdits", "--restricted"]),
                Modo::Comandos => v(&["--permission-mode", "acceptEdits", "--allowedTools", "Bash", "PowerShell"]),
            });
            if let Some(s) = sessao {
                a.extend(v(&["--resume", s]));
            }
            a.extend(modelo);
            if !extras.is_empty() {
                a.push("--add-dir".into());
                a.extend(extras.iter().map(|d| d.to_string_lossy().into_owned()));
            }
            (a, Formato::ClaudeStream)
        }
        "codex" => {
            // `-` = orientação pelo stdin. O sandbox vai por -c (o `exec resume` não tem --sandbox).
            let sandbox = match modo {
                Modo::Planejar => "sandbox_mode=\"read-only\"",
                _ => "sandbox_mode=\"workspace-write\"",
            };
            let mut a = v(&["exec"]);
            if sessao.is_some() {
                a.push("resume".into());
            }
            a.extend(v(&["--json", "--skip-git-repo-check", "-c", sandbox]));
            a.extend(modelo);
            if let Some(s) = sessao {
                a.push(s.into());
            }
            a.push("-".into());
            (a, Formato::CodexJson)
        }
        _ => {
            let p = cfg.ia_personalizadas.iter().find(|p| p.id == cli_id).ok_or("CLI desconhecida.")?;
            (p.args_auto.clone().unwrap_or_default(), Formato::Texto)
        }
    })
}

/* ---------- Eventos (o que a tela recebe) ---------- */

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "tipo", rename_all = "camelCase")]
pub enum Evento {
    /// Resposta da IA (Markdown).
    Texto { texto: String },
    /// Ação da IA numa linha ("Leu `app/User.php`").
    Acao { texto: String },
    Erro { texto: String },
    /// Aviso do JJPHPMY (snapshot, tempo...).
    Aviso { texto: String },
    /// Fim: status "ok", "erro", "parado" ou "tempo"; arquivos alterados (git).
    #[serde(rename_all = "camelCase")]
    Fim {
        run_id: String,
        status: String,
        duracao_ms: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        custo_usd: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        tokens: Option<u64>,
        arquivos: Vec<Mudanca>,
    },
}

/// O que cada linha da saída da CLI traz, além dos eventos.
#[derive(Debug, Default, PartialEq)]
pub struct Linha {
    pub eventos: Vec<Evento>,
    pub sessao: Option<String>,
    pub custo_usd: Option<f64>,
    pub tokens: Option<u64>,
    /// A própria CLI informou erro no resultado.
    pub falhou: bool,
}

/// Caminho relativo à pasta do projeto, com barras normais.
fn relativo(dir: &Path, p: &str) -> String {
    let base = dir.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_lowercase();
    let q = p.replace('\\', "/");
    if q.to_lowercase().starts_with(&format!("{base}/")) {
        q[base.len() + 1..].to_string()
    } else {
        q
    }
}

fn curto(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > max {
        format!("{}…", s.chars().take(max).collect::<String>())
    } else {
        s
    }
}

fn acao_claude(dir: &Path, nome: &str, input: &serde_json::Value) -> String {
    let campo = |k: &str| input.get(k).and_then(|v| v.as_str()).unwrap_or("");
    let arq = || relativo(dir, campo("file_path").max(campo("notebook_path")));
    match nome {
        "Read" => format!("Leu `{}`", arq()),
        "Write" => format!("Gravou `{}`", arq()),
        "Edit" | "MultiEdit" | "NotebookEdit" => format!("Editou `{}`", arq()),
        "Bash" | "PowerShell" => format!("Rodou `{}`", curto(campo("command"), 160)),
        "Grep" => format!("Buscou `{}`", curto(campo("pattern"), 100)),
        "Glob" => format!("Procurou arquivos `{}`", curto(campo("pattern"), 100)),
        "WebFetch" => format!("Abriu {}", curto(campo("url"), 160)),
        "WebSearch" => format!("Pesquisou `{}`", curto(campo("query"), 100)),
        "TodoWrite" => "Atualizou a lista de tarefas".into(),
        "ExitPlanMode" => "Terminou o plano".into(),
        outro => format!("Usou {}", curto(outro, 60)),
    }
}

/// Uma linha do `claude -p --output-format stream-json --verbose`.
pub fn parse_claude(dir: &Path, linha: &str) -> Linha {
    let mut r = Linha::default();
    let Ok(d) = serde_json::from_str::<serde_json::Value>(linha) else {
        return r;
    };
    let tipo = d.get("type").and_then(|v| v.as_str()).unwrap_or("");
    if let Some(s) = d.get("session_id").and_then(|v| v.as_str()).filter(|s| valid_sessao(s)) {
        r.sessao = Some(s.into());
    }
    match tipo {
        "assistant" => {
            let content = d.pointer("/message/content").and_then(|v| v.as_array()).cloned().unwrap_or_default();
            for c in content {
                match c.get("type").and_then(|v| v.as_str()) {
                    Some("text") => {
                        let t = c.get("text").and_then(|v| v.as_str()).unwrap_or("");
                        if !t.trim().is_empty() {
                            r.eventos.push(Evento::Texto { texto: t.into() });
                        }
                    }
                    Some("tool_use") => {
                        let nome = c.get("name").and_then(|v| v.as_str()).unwrap_or("");
                        let input = c.get("input").cloned().unwrap_or_default();
                        r.eventos.push(Evento::Acao { texto: acao_claude(dir, nome, &input) });
                        // No modo planejar o plano final vem nesta ferramenta: vira texto.
                        if nome == "ExitPlanMode" {
                            if let Some(plano) = input.get("plan").and_then(|v| v.as_str()).filter(|t| !t.trim().is_empty()) {
                                r.eventos.push(Evento::Texto { texto: plano.into() });
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        "result" => {
            // Ao continuar uma conversa (--resume), total_cost_usd e usage são o
            // acumulado da sessão. O custo desta execução vem em
            // model_usage_since_last_result (conferido no Claude Code 2.1.332).
            if let Some(m) = d.get("model_usage_since_last_result").and_then(|v| v.as_object()).filter(|m| !m.is_empty()) {
                let soma = |k: &str| m.values().filter_map(|x| x.get(k)).filter_map(|v| v.as_f64()).sum::<f64>();
                r.custo_usd = Some(soma("costUSD"));
                let total = soma("inputTokens") + soma("outputTokens") + soma("cacheReadInputTokens") + soma("cacheCreationInputTokens");
                r.tokens = (total > 0.0).then_some(total as u64);
            } else {
                r.custo_usd = d.get("total_cost_usd").and_then(|v| v.as_f64());
                let u = d.get("usage");
                let n = |k: &str| u.and_then(|u| u.get(k)).and_then(|v| v.as_u64()).unwrap_or(0);
                let total = n("input_tokens") + n("output_tokens") + n("cache_read_input_tokens") + n("cache_creation_input_tokens");
                r.tokens = (total > 0).then_some(total);
            }
            if d.get("is_error").and_then(|v| v.as_bool()).unwrap_or(false) {
                r.falhou = true;
                let msg = d.get("result").and_then(|v| v.as_str()).unwrap_or("A CLI informou um erro.");
                r.eventos.push(Evento::Erro { texto: msg.into() });
            }
        }
        _ => {}
    }
    r
}

/// Uma linha do `codex exec --json`.
pub fn parse_codex(dir: &Path, linha: &str) -> Linha {
    let mut r = Linha::default();
    let Ok(d) = serde_json::from_str::<serde_json::Value>(linha) else {
        return r;
    };
    let tipo = d.get("type").and_then(|v| v.as_str()).unwrap_or("");
    let item = d.get("item");
    let item_tipo = item.and_then(|i| i.get("type")).and_then(|v| v.as_str()).unwrap_or("");
    match (tipo, item_tipo) {
        ("thread.started", _) => {
            r.sessao = d.get("thread_id").and_then(|v| v.as_str()).filter(|s| valid_sessao(s)).map(String::from);
        }
        ("item.completed", "agent_message") => {
            let t = item.and_then(|i| i.get("text")).and_then(|v| v.as_str()).unwrap_or("");
            if !t.trim().is_empty() {
                r.eventos.push(Evento::Texto { texto: t.into() });
            }
        }
        ("item.started", "command_execution") => {
            let c = item.and_then(|i| i.get("command")).and_then(|v| v.as_str()).unwrap_or("");
            r.eventos.push(Evento::Acao { texto: format!("Rodou `{}`", curto(c, 160)) });
        }
        ("item.completed", "file_change") => {
            let changes = item.and_then(|i| i.get("changes")).and_then(|v| v.as_array()).cloned().unwrap_or_default();
            for c in changes {
                let p = relativo(dir, c.get("path").and_then(|v| v.as_str()).unwrap_or(""));
                let verbo = match c.get("kind").and_then(|v| v.as_str()) {
                    Some("add") => "Criou",
                    Some("delete") => "Apagou",
                    _ => "Editou",
                };
                r.eventos.push(Evento::Acao { texto: format!("{verbo} `{p}`") });
            }
        }
        ("turn.completed", _) => {
            let u = d.get("usage");
            let n = |k: &str| u.and_then(|u| u.get(k)).and_then(|v| v.as_u64()).unwrap_or(0);
            let total = n("input_tokens") + n("output_tokens");
            r.tokens = (total > 0).then_some(total);
        }
        ("error", _) => {
            // O Codex avisa assim tentativas de reconexão; falha de verdade é turn.failed.
            let msg = d.get("message").and_then(|v| v.as_str()).unwrap_or("");
            if !msg.is_empty() {
                r.eventos.push(Evento::Aviso { texto: msg.into() });
            }
        }
        ("turn.failed", _) => {
            r.falhou = true;
            let msg = d
                .pointer("/error/message")
                .or_else(|| d.get("message"))
                .and_then(|v| v.as_str())
                .unwrap_or("A CLI informou um erro.");
            r.eventos.push(Evento::Erro { texto: msg.into() });
        }
        _ => {}
    }
    r
}

/// Tira as sequências ANSI (cores, cursor) de uma linha de texto.
pub fn sem_ansi(s: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(\x07|\x1b\\)|\x1b[@-Z\\-_]").unwrap());
    re.replace_all(s, "").replace('\r', "")
}

pub fn parse_linha(formato: Formato, dir: &Path, linha: &str) -> Linha {
    match formato {
        Formato::ClaudeStream => parse_claude(dir, linha),
        Formato::CodexJson => parse_codex(dir, linha),
        Formato::Texto => Linha { eventos: vec![Evento::Texto { texto: format!("{}\n", sem_ansi(linha)) }], ..Default::default() },
    }
}

/* ---------- Ponto de restauração (git com índice temporário) ---------- */

/// Árvore com o estado atual da pasta (alterações não commitadas e arquivos
/// novos, respeitando o .gitignore), sem tocar no índice real nem nos arquivos.
/// Pasta onde o JJPHPMY guarda os objetos dos pontos de restauração
/// (`data\painel\ia\objetos`). Definida pelo app ao abrir; sem ela, os objetos
/// vão para o `.git` do projeto (como até a 0.7.0).
fn base_objetos() -> &'static Mutex<Option<PathBuf>> {
    static B: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
    B.get_or_init(Default::default)
}

pub fn definir_objetos(base: PathBuf) {
    *base_objetos().lock().unwrap_or_else(|e| e.into_inner()) = Some(base);
}

/// (pasta de objetos do JJPHPMY para este repositório, `.git/objects` dele).
/// Assim o `git gc` do projeto não apaga os pontos de restauração e o `.git`
/// do projeto nem é tocado. `None`: sem base, repositório sem `.git` comum
/// (worktree, submódulo) ou caminho com `;` (separador do Windows).
fn objetos_de(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    use sha2::{Digest, Sha256};
    let base = base_objetos().lock().unwrap_or_else(|e| e.into_inner()).clone()?;
    let do_repo = dir.join(".git").join("objects");
    if !do_repo.is_dir() {
        return None;
    }
    let chave = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf()).to_string_lossy().to_lowercase();
    let nome: String = format!("{:x}", Sha256::digest(chave.as_bytes())).chars().take(16).collect();
    let nossos = base.join(nome);
    let ok = |p: &Path| !p.to_string_lossy().contains(';');
    if !ok(&nossos) || !ok(&do_repo) || fs::create_dir_all(&nossos).is_err() {
        return None;
    }
    Some((nossos, do_repo))
}

/// Variáveis para ler os objetos do JJPHPMY junto com os do projeto.
pub fn env_leitura(dir: &Path) -> Vec<(&'static str, std::ffi::OsString)> {
    objetos_de(dir).map(|(nossos, _)| vec![("GIT_ALTERNATE_OBJECT_DIRECTORIES", nossos.into_os_string())]).unwrap_or_default()
}

/// Variáveis para gravar objetos novos na pasta do JJPHPMY (lendo os do projeto).
fn env_escrita(dir: &Path) -> Vec<(&'static str, std::ffi::OsString)> {
    objetos_de(dir)
        .map(|(nossos, do_repo)| vec![("GIT_OBJECT_DIRECTORY", nossos.into_os_string()), ("GIT_ALTERNATE_OBJECT_DIRECTORIES", do_repo.into_os_string())])
        .unwrap_or_default()
}

/// Roda o git com as variáveis dadas; erro se o código não for 0.
fn git_env(git_exe: &Path, dir: &Path, args: &[&str], env: &[(&'static str, std::ffi::OsString)]) -> Result<String, String> {
    let e: Vec<(&str, &std::ffi::OsStr)> = env.iter().map(|(k, v)| (*k, v.as_os_str())).collect();
    match git::run_with(git_exe, dir, args, &e, None, GIT_SNAPSHOT)? {
        (0, out) => Ok(out),
        (c, _) => Err(format!("git {} terminou com código {c}.", args.first().unwrap_or(&""))),
    }
}

pub fn snapshot(git_exe: &Path, dir: &Path, indice: &Path) -> Result<String, String> {
    let _ = fs::remove_file(indice);
    let mut env_dono = vec![("GIT_INDEX_FILE", indice.as_os_str().to_os_string())];
    env_dono.extend(env_escrita(dir));
    let env: Vec<(&str, &std::ffi::OsStr)> = env_dono.iter().map(|(k, v)| (*k, v.as_os_str())).collect();
    let roda = |args: &[&str]| -> Result<String, String> {
        match git::run_with(git_exe, dir, args, &env, None, GIT_SNAPSHOT)? {
            (0, out) => Ok(out),
            (c, _) => Err(format!("git {} terminou com código {c}.", args.first().unwrap_or(&""))),
        }
    };
    let tem_head = matches!(git::run_any(git_exe, dir, &["rev-parse", "--verify", "--quiet", "HEAD"]), Ok((0, _)));
    let r = (|| {
        roda(if tem_head { &["read-tree", "HEAD"] } else { &["read-tree", "--empty"] })?;
        roda(&["add", "-A"])?;
        let arvore = roda(&["write-tree"])?.trim().to_string();
        git::valid_hash(&arvore)?;
        Ok(arvore)
    })();
    let _ = fs::remove_file(indice);
    r.map_err(|e: String| format!("Não foi possível criar o ponto de restauração: {e}"))
}

/// Saída de `diff-tree -z --name-status`: "M\0caminho\0A\0caminho\0" (sem
/// aspas nem escapes, mesmo com tab ou aspas no nome).
pub fn parse_name_status_z(text: &str) -> Vec<Mudanca> {
    let partes: Vec<&str> = text.split('\0').collect();
    partes
        .chunks(2)
        .filter(|c| c.len() == 2 && !c[0].is_empty() && !c[1].is_empty())
        .map(|c| Mudanca { status: c[0].chars().next().unwrap_or('M').to_string(), caminho: c[1].into(), antigo: None })
        .collect()
}

/// Arquivos que mudaram entre duas árvores.
pub fn mudancas(git_exe: &Path, dir: &Path, antes: &str, depois: &str) -> Result<Vec<Mudanca>, String> {
    git::valid_hash(antes)?;
    git::valid_hash(depois)?;
    let out = git_env(git_exe, dir, &["diff-tree", "-r", "-z", "--name-status", "--no-renames", antes, depois], &env_leitura(dir))?;
    Ok(parse_name_status_z(&out))
}

/// Diff de um arquivo entre as duas árvores (sensível mascarado até `revelar`).
pub fn diff(git_exe: &Path, dir: &Path, antes: &str, depois: &str, caminho: &str, revelar: bool) -> Result<Diff, String> {
    git::valid_hash(antes)?;
    git::valid_hash(depois)?;
    let rel = super::valid_rel(caminho)?;
    // Só um arquivo da lista de mudanças, e com caminho literal (sem curinga).
    if !mudancas(git_exe, dir, antes, depois)?.iter().any(|m| m.caminho == rel) {
        return Err(format!("{rel} não foi alterado nesta execução."));
    }
    let out = git_env(
        git_exe,
        dir,
        &["--literal-pathspecs", "diff", "--no-color", "--no-ext-diff", "--no-textconv", "--no-renames", antes, depois, "--", &rel],
        &env_leitura(dir),
    )?;
    Ok(git::mascarar_diff(&rel, out, revelar))
}

/// O arquivo na pasta está como na árvore `arvore`? (Fora da árvore: não
/// pode existir. Dentro: mesmo blob do git.)
fn igual_a(git_exe: &Path, dir: &Path, arvore: &str, caminho: &str) -> bool {
    let Ok(rel) = super::valid_rel(caminho) else { return false };
    let existe = dir.join(rel.replace('/', "\\")).is_file();
    let alvo = format!("{arvore}:{rel}");
    match git_env(git_exe, dir, &["rev-parse", "--verify", "--quiet", &alvo], &env_leitura(dir)).map(|b| (0, b)) {
        Ok((0, blob)) => {
            existe && matches!(git::run_any(git_exe, dir, &["hash-object", "--", &rel]), Ok((0, h)) if h.trim() == blob.trim())
        }
        _ => !existe,
    }
}

/// `p` (que pode não existir) fica dentro de `base`? Confere o pai que existe.
fn dentro(base: &Path, p: &Path) -> bool {
    let mut atual = Some(p);
    while let Some(c) = atual {
        if let Ok(real) = c.canonicalize() {
            return real.starts_with(base);
        }
        atual = c.parent();
    }
    false
}

/// Desfaz o que a IA mudou: arquivos alterados ou apagados voltam da árvore
/// "antes" (só na pasta, sem mexer no índice); criados pela IA são apagados
/// (e as pastas que ficarem vazias). `caminhos = None` desfaz tudo; senão, só
/// os que estão nas mudanças. Continua nos erros e diz o que não conseguiu.
pub fn desfazer(git_exe: &Path, dir: &Path, antes: &str, depois: &str, caminhos: Option<&[String]>) -> Result<Vec<String>, String> {
    let todas = mudancas(git_exe, dir, antes, depois)?;
    let base = dir.canonicalize().map_err(|e| e.to_string())?;
    let escolhidas: Vec<&Mudanca> = match caminhos {
        None => todas.iter().collect(),
        Some(c) => todas.iter().filter(|m| c.contains(&m.caminho)).collect(),
    };
    // Já desfeitos (iguais ao "antes") ficam como feitos. Os outros só se ainda
    // estão como a IA deixou: senão o Desfazer apagaria trabalho posterior.
    let mut ja_feitos = Vec::new();
    let mut pendentes = Vec::new();
    let mut mudaram = Vec::new();
    for m in escolhidas {
        if igual_a(git_exe, dir, antes, &m.caminho) {
            ja_feitos.push(m.caminho.clone());
        } else if igual_a(git_exe, dir, depois, &m.caminho) {
            pendentes.push(m);
        } else {
            mudaram.push(m.caminho.clone());
        }
    }
    let escolhidas = pendentes;
    if !mudaram.is_empty() {
        return Err(format!(
            "Estes arquivos mudaram depois da execução da IA e não foram desfeitos (para não perder esse trabalho): {}. Desfaça só os outros ou reverta estes à mão.",
            mudaram.join(", ")
        ));
    }
    let mut restaurar = Vec::new();
    let mut feitos = ja_feitos;
    let mut erros = Vec::new();
    for m in &escolhidas {
        let rel = match super::valid_rel(&m.caminho) {
            Ok(r) => r,
            Err(e) => {
                erros.push(e);
                continue;
            }
        };
        let p = dir.join(rel.replace('/', "\\"));
        if !dentro(&base, &p) {
            erros.push(format!("{rel}: fora do projeto (junção ou link)"));
            continue;
        }
        if m.status != "A" {
            restaurar.push(rel);
            continue;
        }
        // Criado pela IA: apaga só o arquivo e as pastas que ficarem vazias.
        if p.is_file() {
            if let Err(e) = fs::remove_file(&p) {
                erros.push(format!("{rel}: {e}"));
                continue;
            }
            let mut pai = p.parent();
            while let Some(d) = pai {
                if !d.starts_with(dir) || d == dir || fs::remove_dir(d).is_err() {
                    break;
                }
                pai = d.parent();
            }
        }
        feitos.push(rel);
    }
    if !restaurar.is_empty() {
        // Lista pelo stdin (sem limite de linha de comando), caminhos literais.
        let mut lista = Vec::new();
        for r in &restaurar {
            lista.extend_from_slice(r.as_bytes());
            lista.push(0);
        }
        let fonte = format!("--source={antes}");
        let args = ["--literal-pathspecs", "restore", &fonte, "--worktree", "--pathspec-from-file=-", "--pathspec-file-nul"];
        let env_l = env_leitura(dir);
        let env_r: Vec<(&str, &std::ffi::OsStr)> = env_l.iter().map(|(k, v)| (*k, v.as_os_str())).collect();
        match git::run_with(git_exe, dir, &args, &env_r, Some(lista), GIT_SNAPSHOT) {
            Ok((0, _)) => feitos.extend(restaurar),
            Ok((c, _)) => erros.push(format!("git restore terminou com código {c} ({} arquivo(s) não voltaram)", restaurar.len())),
            Err(e) => erros.push(e),
        }
    }
    if erros.is_empty() {
        Ok(feitos)
    } else {
        Err(format!("Desfeito: {}. Não foi possível: {}.", if feitos.is_empty() { "nada".into() } else { feitos.join(", ") }, erros.join("; ")))
    }
}

/* ---------- Histórico (fora do projeto e do www) ---------- */

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Registro {
    pub run_id: String,
    /// Projeto (id do painel).
    pub pasta: String,
    /// Unix (s).
    pub data: i64,
    pub cli: String,
    pub cli_nome: String,
    pub versao: Option<String>,
    pub modo: String,
    pub orientacao: String,
    pub sessao: Option<String>,
    pub status: String,
    pub duracao_ms: u64,
    pub custo_usd: Option<f64>,
    pub tokens: Option<u64>,
    pub arquivos: Vec<Registrado>,
    /// Arquivos alterados que a IA não editou (aviso, modo "editar").
    pub fora: Vec<String>,
    /// Árvores do ponto de restauração (sem git: vazias).
    pub antes: Option<String>,
    pub depois: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Registrado {
    pub status: String,
    pub caminho: String,
}

/// `data\painel\ia\projetos\{pasta}` (o "/" das subpastas vira "%2F").
pub fn pasta_hist(layout: &Layout, pasta: &str) -> PathBuf {
    // No Windows "Foo" e "foo" são a mesma pasta: o histórico também.
    let nome = chave(pasta).replace('%', "%25").replace('/', "%2F");
    layout.dir(&["data", "painel", "ia", "projetos"]).join(nome)
}

/// Pasta do projeto como chave (sem diferenciar maiúsculas, como o Windows).
pub fn chave(pasta: &str) -> String {
    pasta.to_lowercase()
}

/// Há uma execução em andamento (ou começando) nesta pasta?
pub fn ocupada(pasta: &str) -> bool {
    let k = chave(pasta);
    ativas().iter().any(|a| chave(&a.pasta) == k) || trava(reservas()).contains(&k)
}

pub fn valid_run_id(id: &str) -> Result<(), String> {
    if id.len() == 20 && id.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err("Execução inválida.".into())
    }
}

pub fn historico(layout: &Layout, pasta: &str) -> Vec<Registro> {
    let f = pasta_hist(layout, pasta).join("historico.jsonl");
    fs::read_to_string(f)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

pub fn registro(layout: &Layout, pasta: &str, run_id: &str) -> Result<Registro, String> {
    valid_run_id(run_id)?;
    historico(layout, pasta).into_iter().find(|r| r.run_id == run_id).ok_or_else(|| "Execução não encontrada no histórico.".into())
}

/// Acrescenta uma execução e mantém as últimas `RETENCAO` (apaga os logs das outras).
fn registrar(layout: &Layout, pasta: &str, r: &Registro) -> Result<(), String> {
    let dir = pasta_hist(layout, pasta);
    let mut todos = historico(layout, pasta);
    todos.retain(|x| x.run_id != r.run_id);
    todos.push(r.clone());
    if todos.len() > RETENCAO {
        for velho in todos.drain(..todos.len() - RETENCAO) {
            let _ = fs::remove_file(dir.join(format!("{}.log", velho.run_id)));
        }
    }
    let texto: String = todos.iter().filter_map(|x| serde_json::to_string(x).ok()).map(|l| l + "\n").collect();
    super::write_atomic(&dir.join("historico.jsonl"), texto.as_bytes())
}

/// As execuções mais recentes de todos os projetos (Monitor de IA).
pub fn recentes(layout: &Layout, limite: usize) -> Vec<Registro> {
    let raiz = layout.dir(&["data", "painel", "ia", "projetos"]);
    let mut todos: Vec<Registro> = fs::read_dir(&raiz)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let nome = e.file_name().to_string_lossy().replace("%2F", "/").replace("%25", "%");
            fs::read_to_string(e.path().join("historico.jsonl")).ok().map(|t| (nome, t))
        })
        .flat_map(|(nome, t)| {
            t.lines()
                .filter_map(|l| serde_json::from_str::<Registro>(l).ok())
                .map(|mut r| {
                    if r.pasta.is_empty() {
                        r.pasta = nome.clone();
                    }
                    r
                })
                .collect::<Vec<_>>()
        })
        .collect();
    todos.sort_by(|a, b| b.data.cmp(&a.data));
    todos.truncate(limite);
    todos
}

/// Orientação salva para reutilizar (vale para todos os projetos).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Modelo {
    pub nome: String,
    pub texto: String,
}

fn arquivo_modelos(layout: &Layout) -> PathBuf {
    layout.dir(&["data", "painel", "ia", "modelos.json"])
}

pub fn modelos_salvos(layout: &Layout) -> Vec<Modelo> {
    fs::read(arquivo_modelos(layout)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn salvar_modelos(layout: &Layout, lista: &[Modelo]) -> Result<(), String> {
    if lista.len() > 200 {
        return Err("No máximo 200 modelos.".into());
    }
    for m in lista {
        if m.nome.trim().is_empty() || m.nome.chars().count() > 80 {
            return Err("Dê um nome de até 80 caracteres para o modelo.".into());
        }
        if m.texto.trim().is_empty() || m.texto.len() > 20_000 {
            return Err(format!("O modelo \"{}\" precisa de um texto de até 20 mil caracteres.", m.nome));
        }
    }
    let json = serde_json::to_vec_pretty(lista).map_err(|e| e.to_string())?;
    super::write_atomic(&arquivo_modelos(layout), &json)
}

/// Eventos de uma execução passada, refeitos a partir do log bruto.
pub fn eventos_do_log(layout: &Layout, pasta: &str, run_id: &str, dir: &Path) -> Result<Vec<Evento>, String> {
    let reg = registro(layout, pasta, run_id)?;
    let formato = match crate::ollama::base(&reg.cli) {
        "claude" => Formato::ClaudeStream,
        "codex" => Formato::CodexJson,
        _ => Formato::Texto,
    };
    let log = fs::read_to_string(pasta_hist(layout, pasta).join(format!("{run_id}.log"))).unwrap_or_default();
    let mut ev: Vec<Evento> = log.lines().flat_map(|l| parse_linha(formato, dir, l).eventos).collect();
    ev.push(Evento::Fim {
        run_id: reg.run_id.clone(),
        status: reg.status.clone(),
        duracao_ms: reg.duracao_ms,
        custo_usd: reg.custo_usd,
        tokens: reg.tokens,
        arquivos: reg.arquivos.iter().map(|a| Mudanca { status: a.status.clone(), caminho: a.caminho.clone(), antigo: None }).collect(),
    });
    Ok(ev)
}

/* ---------- Execuções em andamento ---------- */

/// Recebe os eventos novos; `false` = a tela fechou o canal (sai da lista).
pub type Canal = Box<dyn FnMut(Vec<Evento>) -> bool + Send>;
/// Aviso para o app (toast, bandeja, selo "IA trabalhando…").
pub type Avisar = Arc<dyn Fn(Aviso) + Send + Sync>;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Aviso {
    /// Começou ou terminou: atualizar o selo dos cards.
    Mudou,
    /// Falta 1 minuto para o tempo-limite.
    QuaseTempo { pasta: String },
    Terminou { pasta: String, status: String, arquivos: usize },
    /// Uma feature do orquestrador parou esperando o usuário ou terminou.
    Feature { texto: String },
}

struct Estado {
    eventos: Vec<Evento>,
    canais: Vec<(usize, Canal)>,
    status: Option<String>,
    parado: bool,
    /// Passou de `EVENTOS_MAX`: texto e ações novas ficam só no log.
    cheio: bool,
}

fn trava<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Pastas (chave) com execução sendo preparada (snapshot, início da CLI).
fn reservas() -> &'static Mutex<std::collections::HashSet<String>> {
    static R: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
    R.get_or_init(Default::default)
}

/// Libera a reserva da pasta ao sair de `iniciar` (com erro ou não).
struct Reserva(String);
impl Drop for Reserva {
    fn drop(&mut self) {
        trava(reservas()).remove(&self.0);
    }
}

pub struct Run {
    pub id: String,
    pub pasta: String,
    pub cli: String,
    pub modo: Modo,
    pub inicio: i64,
    job: Job,
    estado: Mutex<Estado>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ativa {
    pub run_id: String,
    pub pasta: String,
    pub cli: String,
    pub modo: String,
    pub inicio: i64,
}

fn runs() -> &'static Mutex<HashMap<String, Arc<Run>>> {
    static R: OnceLock<Mutex<HashMap<String, Arc<Run>>>> = OnceLock::new();
    R.get_or_init(Default::default)
}

impl Run {
    fn ativa(&self) -> bool {
        self.estado.lock().unwrap_or_else(|e| e.into_inner()).status.is_none()
    }
    fn push(&self, ev: Vec<Evento>) {
        if ev.is_empty() {
            return;
        }
        let mut e = trava(&self.estado);
        for x in ev {
            let essencial = matches!(x, Evento::Erro { .. } | Evento::Fim { .. });
            if e.eventos.len() < EVENTOS_MAX || essencial {
                e.eventos.push(x);
            } else if !e.cheio {
                e.cheio = true;
                e.eventos.push(Evento::Aviso { texto: "Saída longa demais: o restante fica só no log da execução.".into() });
            }
        }
    }
    /// Manda a cada canal o que ele ainda não recebeu (chamado a cada ~50 ms).
    /// Os canais são chamados fora do lock.
    fn flush(&self) {
        let (mut canais, eventos) = {
            let mut e = trava(&self.estado);
            (std::mem::take(&mut e.canais), e.eventos.clone())
        };
        let total = eventos.len();
        canais.retain_mut(|(pos, canal)| {
            if *pos >= total {
                return true;
            }
            let novos = eventos[*pos..].to_vec();
            *pos = total;
            canal(novos)
        });
        let mut e = trava(&self.estado);
        canais.append(&mut e.canais);
        e.canais = canais;
    }
}

pub fn ativas() -> Vec<Ativa> {
    let mut v: Vec<Ativa> = runs()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .filter(|r| r.ativa())
        .map(|r| Ativa { run_id: r.id.clone(), pasta: r.pasta.clone(), cli: r.cli.clone(), modo: r.modo.id().into(), inicio: r.inicio })
        .collect();
    v.sort_by_key(|a| a.inicio);
    v
}

/// Liga um canal a uma execução: recebe tudo o que já saiu e o que vier.
/// Devolve se ainda está rodando.
pub fn anexar(run_id: &str, canal: Canal) -> Result<bool, String> {
    valid_run_id(run_id)?;
    let run = runs().lock().unwrap_or_else(|e| e.into_inner()).get(run_id).cloned().ok_or("Execução não encontrada (veja o histórico).")?;
    let ativa = run.ativa();
    run.estado.lock().unwrap_or_else(|e| e.into_inner()).canais.push((0, canal));
    run.flush();
    Ok(ativa)
}

pub fn parar(run_id: &str) -> Result<(), String> {
    valid_run_id(run_id)?;
    let run = runs().lock().unwrap_or_else(|e| e.into_inner()).get(run_id).cloned().ok_or("Execução não encontrada.")?;
    run.estado.lock().unwrap_or_else(|e| e.into_inner()).parado = true;
    run.job.terminate();
    Ok(())
}

pub fn parar_todas() {
    for a in ativas() {
        let _ = parar(&a.run_id);
    }
}

/// Tudo o que uma execução precisa, já validado.
pub struct Pedido {
    pub pasta: String,
    pub dir: PathBuf,
    pub cli: String,
    pub cli_nome: String,
    pub versao: Option<String>,
    pub exe: PathBuf,
    pub modo: Modo,
    pub orientacao: String,
    pub continuar: bool,
    pub git: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    pub max_execucoes: usize,
    pub timeout: Duration,
    /// Outras pastas que a CLI pode ler (só Claude Code; validadas pelo resolver).
    pub extras: Vec<PathBuf>,
    /// Modelo do Ollama escolhido na tela (variantes "+ Ollama"); `None` = o de Configurações.
    pub modelo: Option<String>,
}

/// Confirmação que a tela precisa pedir antes de enviar (o motor recusa sem ela).
pub fn precisa_confirmar(modo: Modo, tem_git: bool) -> Option<&'static str> {
    match (modo, tem_git) {
        (Modo::Comandos, true) => Some("A IA vai poder editar arquivos e rodar comandos (testes, artisan, npm) neste projeto."),
        (Modo::Comandos, false) => Some("A IA vai poder editar arquivos e rodar comandos, e este projeto não tem git: as alterações não poderão ser desfeitas pelo JJPHPMY."),
        (Modo::Editar, false) => Some("Este projeto não tem git: as alterações da IA não poderão ser desfeitas pelo JJPHPMY."),
        _ => None,
    }
}


/// Lê uma linha guardando no máximo `max` bytes (o excedente é descartado).
/// `false` no fim da saída.
fn ler_linha(br: &mut impl BufRead, buf: &mut Vec<u8>, max: usize) -> bool {
    let mut leu = false;
    loop {
        let disp = match br.fill_buf() {
            Ok(d) => d,
            Err(_) => return leu,
        };
        if disp.is_empty() {
            return leu;
        }
        leu = true;
        let (fim, n) = match disp.iter().position(|&b| b == b'\n') {
            Some(i) => (true, i + 1),
            None => (false, disp.len()),
        };
        let cabe = max.saturating_sub(buf.len()).min(n);
        buf.extend_from_slice(&disp[..cabe]);
        br.consume(n);
        if fim {
            return true;
        }
    }
}

fn novo_id() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static N: AtomicU32 = AtomicU32::new(0);
    let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_micros() as u64).unwrap_or(0);
    let n = N.fetch_add(1, Ordering::Relaxed) ^ std::process::id().rotate_left(16);
    format!("{:012x}{:08x}", t & 0xffff_ffff_ffff, n)
}

#[derive(Default)]
struct Resultado {
    sessao: Option<String>,
    custo_usd: Option<f64>,
    tokens: Option<u64>,
    falhou: bool,
    /// Arquivos que a própria IA disse que editou, criou ou apagou.
    tocados: std::collections::HashSet<String>,
}

/// Caminho de uma ação de edição ("Editou `src/a.php`"), em minúsculas.
pub fn caminho_editado(acao: &str) -> Option<String> {
    let (verbo, resto) = acao.split_once(" `")?;
    if !["Editou", "Gravou", "Criou", "Apagou"].contains(&verbo) {
        return None;
    }
    let c = resto.strip_suffix('`')?.replace('\\', "/").to_lowercase();
    // "./src/a.php" e "src//a.php" são o mesmo arquivo que "src/a.php".
    let partes: Vec<&str> = c.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    Some(partes.join("/"))
}

/// Arquivos alterados que a IA não disse que editou (o usuário, ou outro
/// programa, pode ter mexido durante a execução). Sem sentido no modo
/// "comandos", em que um comando muda arquivos sem aparecer como edição.
pub fn alterados_fora(modo: Modo, arquivos: &[Mudanca], tocados: &std::collections::HashSet<String>) -> Vec<String> {
    if modo != Modo::Editar {
        return vec![];
    }
    arquivos.iter().filter(|m| !tocados.contains(&m.caminho.to_lowercase())).map(|m| m.caminho.clone()).collect()
}

/// Começa uma execução em segundo plano e devolve o `runId`.
pub fn iniciar(cfg: &Config, layout: &Layout, mut p: Pedido, confirmado: bool, avisar: Avisar) -> Result<String, String> {
    // Modelo do Ollama escolhido na tela vale só para esta execução; o nome
    // registrado mostra qual foi ("Claude Code + Ollama · qwen3-coder:30b").
    let cfg_modelo;
    let cfg = match p.modelo.as_deref().map(str::trim).filter(|m| !m.is_empty() && crate::ollama::e_variante(&p.cli)) {
        Some(m) => {
            if !crate::ollama::valid_modelo(m) {
                return Err(format!("Nome de modelo do Ollama inválido: {m}"));
            }
            let mut c = cfg.clone();
            c.settings.ollama_modelo = m.to_string();
            cfg_modelo = c;
            &cfg_modelo
        }
        None => cfg,
    };
    if crate::ollama::e_variante(&p.cli) && !cfg.settings.ollama_modelo.trim().is_empty() {
        p.cli_nome = format!("{} · {}", p.cli_nome, cfg.settings.ollama_modelo.trim());
    }
    if p.orientacao.trim().is_empty() {
        return Err("Escreva a orientação para a IA.".into());
    }
    if p.orientacao.len() > 100_000 {
        return Err("A orientação passa de 100 mil caracteres.".into());
    }
    let git_exe = p.git.clone().filter(|_| p.dir.join(".git").exists());
    if precisa_confirmar(p.modo, git_exe.is_some()).is_some() && !confirmado {
        return Err("Confirme o envio: este modo pede confirmação.".into());
    }
    // Variante com Ollama: modelo escolhido e serviço no ar, antes do snapshot.
    crate::ollama::conferir(cfg, &p.cli)?;
    let env_ollama = crate::ollama::env(cfg, &p.cli)?;
    // Checa os limites e reserva a pasta sob o mesmo lock (dois pedidos juntos não passam).
    let k = chave(&p.pasta);
    let reserva = {
        let r = trava(runs());
        let mut res = trava(reservas());
        let ativas: Vec<&Arc<Run>> = r.values().filter(|r| r.ativa()).collect();
        if res.contains(&k) || ativas.iter().any(|r| chave(&r.pasta) == k) {
            return Err("Já há uma IA trabalhando neste projeto. Espere terminar ou clique em Parar.".into());
        }
        if ativas.len() + res.len() >= p.max_execucoes.max(1) {
            return Err(format!("Já há {} execuções de IA ao mesmo tempo (o limite está em Configurações).", ativas.len() + res.len()));
        }
        res.insert(k.clone());
        Reserva(k.clone())
    };
    // Continuar: a última sessão desta CLI neste projeto (sem ela, conversa nova).
    let sessao = if p.continuar {
        historico(layout, &p.pasta).into_iter().rev().find(|r| r.cli == p.cli && r.sessao.is_some()).and_then(|r| r.sessao)
    } else {
        None
    };
    let (args, formato) = argumentos_com(cfg, &p.cli, p.modo, sessao.as_deref(), &p.extras)?;
    let id = novo_id();
    let hist = pasta_hist(layout, &p.pasta);
    fs::create_dir_all(&hist).map_err(|e| format!("Não foi possível criar {}: {e}", hist.display()))?;

    let mut avisos = Vec::new();
    let antes = match (&git_exe, p.modo.edita()) {
        (Some(g), true) => {
            let a = snapshot(g, &p.dir, &hist.join(format!("{id}.index")))?;
            avisos.push(Evento::Aviso {
                texto: "Ponto de restauração criado. Arquivos ignorados pelo .gitignore (como .env e vendor/) ficam de fora e não podem ser desfeitos.".into(),
            });
            Some(a)
        }
        (None, true) => {
            avisos.push(Evento::Aviso { texto: "Este projeto não tem git: as alterações da IA não poderão ser desfeitas pelo JJPHPMY.".into() });
            None
        }
        _ => None,
    };
    if let Some(s) = &sessao {
        avisos.push(Evento::Aviso { texto: format!("Continuando a conversa anterior ({}…).", &s[..8]) });
    }

    let mut cmd = Command::new(&p.exe);
    cmd.args(&args)
        .current_dir(&p.dir)
        .env("NO_COLOR", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in p.env.iter().chain(&env_ollama) {
        cmd.env(k, v);
    }
    let job = Job::new()?;
    let mut child = hidden(&mut cmd).spawn().map_err(|e| format!("Não foi possível iniciar {}: {e}", p.cli_nome))?;
    if !job.assign(&child) {
        let _ = child.kill();
        return Err(format!("Não foi possível controlar o processo de {} (Job Object do Windows).", p.cli_nome));
    }

    // A orientação vai pelo stdin: nunca passa por uma linha de comando (nem pelo cmd.exe dos .cmd).
    if let Some(mut entrada) = child.stdin.take() {
        let texto = p.orientacao.clone().into_bytes();
        std::thread::spawn(move || {
            let _ = entrada.write_all(&texto);
        });
    }
    let (Some(saida), Some(erros)) = (child.stdout.take(), child.stderr.take()) else {
        job.terminate();
        return Err("Sem saída da CLI.".into());
    };

    let run = Arc::new(Run {
        id: id.clone(),
        pasta: p.pasta.clone(),
        cli: p.cli.clone(),
        modo: p.modo,
        inicio: super::now(),
        job,
        estado: Mutex::new(Estado { eventos: avisos, canais: Vec::new(), status: None, parado: false, cheio: false }),
    });
    {
        let mut r = runs().lock().unwrap_or_else(|e| e.into_inner());
        // Ficam na memória só a última terminada de cada projeto e, no total, as mais recentes.
        r.retain(|_, x| x.ativa() || chave(&x.pasta) != k);
        let mut terminadas: Vec<(i64, String)> = r.values().filter(|x| !x.ativa()).map(|x| (x.inicio, x.id.clone())).collect();
        terminadas.sort();
        let sobra = terminadas.len().saturating_sub(TERMINADAS_MAX);
        for (_, velho) in terminadas.into_iter().take(sobra) {
            r.remove(&velho);
        }
        r.insert(id.clone(), run.clone());
    }
    drop(reserva);
    avisar(Aviso::Mudou);

    let resultado = Arc::new(Mutex::new(Resultado { sessao: sessao.clone(), ..Default::default() }));
    let log_path = hist.join(format!("{id}.log"));
    let (r1, res1, dir1) = (run.clone(), resultado.clone(), p.dir.clone());
    let leitor = std::thread::spawn(move || {
        let mut log = fs::File::create(&log_path).ok();
        let mut gravado: u64 = 0;
        let mut br = BufReader::new(saida);
        let mut buf = Vec::new();
        while ler_linha(&mut br, &mut buf, LINHA_MAX) {
            let linha = String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']).to_string();
            buf.clear();
            if let Some(f) = log.as_mut().filter(|_| gravado < LOG_MAX) {
                gravado += linha.len() as u64 + 1;
                let _ = writeln!(f, "{linha}");
            }
            let l = parse_linha(formato, &dir1, &linha);
            {
                let mut res = res1.lock().unwrap_or_else(|e| e.into_inner());
                if l.sessao.is_some() {
                    res.sessao = l.sessao.clone();
                }
                res.custo_usd = l.custo_usd.or(res.custo_usd);
                res.tokens = l.tokens.or(res.tokens);
                res.falhou |= l.falhou;
                for e in &l.eventos {
                    if let Evento::Acao { texto } = e {
                        res.tocados.extend(caminho_editado(texto));
                    }
                }
            }
            r1.push(l.eventos);
        }
    });
    let stderr_linhas = Arc::new(Mutex::new(std::collections::VecDeque::new()));
    let se = stderr_linhas.clone();
    let leitor_err = std::thread::spawn(move || {
        let mut br = BufReader::new(erros);
        let mut buf = Vec::new();
        while ler_linha(&mut br, &mut buf, 16 * 1024) {
            let l = sem_ansi(String::from_utf8_lossy(&buf).trim_end());
            buf.clear();
            let mut v = se.lock().unwrap_or_else(|e| e.into_inner());
            if v.len() >= STDERR_MAX {
                v.pop_front();
            }
            v.push_back(l);
        }
    });

    // Envia os eventos novos às telas ligadas a cada ~50 ms.
    let r2 = run.clone();
    std::thread::spawn(move || loop {
        let fim = !r2.ativa();
        r2.flush();
        if fim {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    });

    let (timeout, pasta, cli, cli_nome, versao, modo, orientacao, dir) =
        (p.timeout, p.pasta.clone(), p.cli.clone(), p.cli_nome.clone(), p.versao.clone(), p.modo, p.orientacao.clone(), p.dir.clone());
    let layout = Layout { base: layout.base.clone() };
    std::thread::spawn(move || {
        let comeco = Instant::now();
        let mut avisou = false;
        let mut estourou = false;
        let codigo = loop {
            match child.try_wait() {
                Ok(Some(s)) => break s.code().unwrap_or(-1),
                Ok(None) => {
                    let passou = comeco.elapsed();
                    if !avisou && timeout > Duration::from_secs(120) && passou + Duration::from_secs(60) >= timeout {
                        avisou = true;
                        avisar(Aviso::QuaseTempo { pasta: pasta.clone() });
                        run.push(vec![Evento::Aviso { texto: "Falta 1 minuto para o tempo-limite: a execução será encerrada.".into() }]);
                    }
                    if passou >= timeout {
                        estourou = true;
                        run.job.terminate();
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(_) => break -1,
            }
        };
        // Encerra o que a IA deixou rodando (servidores, watchers) e espera a saída acabar.
        run.job.terminate();
        let _ = leitor.join();
        let _ = leitor_err.join();
        let res = std::mem::take(&mut *resultado.lock().unwrap_or_else(|e| e.into_inner()));
        let parado = run.estado.lock().unwrap_or_else(|e| e.into_inner()).parado;
        let status = if parado {
            "parado"
        } else if estourou {
            "tempo"
        } else if codigo != 0 || res.falhou {
            "erro"
        } else {
            "ok"
        };
        if status == "erro" {
            let ja_tem_erro = run.estado.lock().unwrap_or_else(|e| e.into_inner()).eventos.iter().any(|e| matches!(e, Evento::Erro { .. }));
            if !ja_tem_erro {
                let fim: Vec<String> = stderr_linhas.lock().unwrap_or_else(|e| e.into_inner()).iter().rev().take(20).rev().cloned().collect();
                let texto = if fim.iter().all(|l| l.trim().is_empty()) {
                    format!("A CLI terminou com o código {codigo}.")
                } else {
                    fim.join("\n")
                };
                run.push(vec![Evento::Erro { texto }]);
            }
        }
        // Ponto de restauração "depois" e a lista do que mudou.
        let mut depois = None;
        let mut arquivos = Vec::new();
        if let (Some(g), Some(a)) = (&git_exe, &antes) {
            match snapshot(g, &dir, &pasta_hist(&layout, &pasta).join(format!("{}.index", run.id))).and_then(|d| {
                let m = mudancas(g, &dir, a, &d)?;
                Ok((d, m))
            }) {
                Ok((d, m)) => {
                    depois = Some(d);
                    arquivos = m;
                }
                Err(e) => run.push(vec![Evento::Erro { texto: e }]),
            }
        }
        // Aviso (melhor esforço): mudou algo que a IA não editou?
        let fora = alterados_fora(modo, &arquivos, &res.tocados);
        if !fora.is_empty() {
            run.push(vec![Evento::Aviso {
                texto: format!(
                    "Estes arquivos mudaram durante a execução, mas a IA não os editou (talvez você ou outro programa): {}. Confira antes de desfazer: o Desfazer volta a versão de antes da execução.",
                    fora.join(", ")
                ),
            }]);
        }
        let duracao_ms = comeco.elapsed().as_millis() as u64;
        let reg = Registro {
            run_id: run.id.clone(),
            pasta: pasta.clone(),
            data: run.inicio,
            cli: cli.clone(),
            cli_nome,
            versao,
            modo: modo.id().into(),
            orientacao,
            sessao: res.sessao,
            status: status.into(),
            duracao_ms,
            // Modelo local (Ollama): sem custo, mesmo que a CLI calcule um preço pelo nome.
            custo_usd: if crate::ollama::e_variante(&cli) { Some(0.0) } else { res.custo_usd },
            tokens: res.tokens,
            arquivos: arquivos.iter().map(|m| Registrado { status: m.status.clone(), caminho: m.caminho.clone() }).collect(),
            fora,
            antes: antes.clone(),
            depois,
        };
        if let Err(e) = registrar(&layout, &pasta, &reg) {
            run.push(vec![Evento::Erro { texto: e }]);
        }
        let n = arquivos.len();
        run.push(vec![Evento::Fim { run_id: run.id.clone(), status: status.into(), duracao_ms, custo_usd: reg.custo_usd, tokens: reg.tokens, arquivos }]);
        run.estado.lock().unwrap_or_else(|e| e.into_inner()).status = Some(status.into());
        run.flush();
        avisar(Aviso::Terminou { pasta: pasta.clone(), status: status.into(), arquivos: n });
        avisar(Aviso::Mudou);
    });
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::CliPersonalizada;

    fn fixture(nome: &str) -> String {
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/painel/ia").join(nome)).unwrap()
    }

    fn temp(nome: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("jjphpmy-ia-run-{nome}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn juntar(formato: Formato, dir: &Path, texto: &str) -> Linha {
        let mut total = Linha::default();
        for l in texto.lines() {
            let r = parse_linha(formato, dir, l);
            total.eventos.extend(r.eventos);
            total.sessao = r.sessao.or(total.sessao);
            total.custo_usd = r.custo_usd.or(total.custo_usd);
            total.tokens = r.tokens.or(total.tokens);
            total.falhou |= r.falhou;
        }
        total
    }

    #[test]
    fn claude_stream_json_real_output() {
        let r = juntar(Formato::ClaudeStream, Path::new(r"C:\jjphpmy\www\meucliente_site"), &fixture("claude-stream.jsonl"));
        assert_eq!(r.sessao.as_deref(), Some("20052be1-6914-4541-a2f7-40178ed73298"));
        assert_eq!(r.eventos[0], Evento::Acao { texto: "Leu `index.php`".into() });
        assert!(matches!(&r.eventos[1], Evento::Texto { texto } if texto.contains("ola")));
        assert_eq!(r.eventos.len(), 2);
        assert!(r.custo_usd.unwrap() > 0.0);
        assert!(r.tokens.unwrap() > 0);
        assert!(!r.falhou);
        // Conversa continuada: vale o custo desde o último resultado, não o acumulado.
        let cont = parse_claude(
            Path::new("C:\\x"),
            r#"{"type":"result","is_error":false,"total_cost_usd":0.49,"usage":{"input_tokens":9},"model_usage_since_last_result":{"m":{"inputTokens":6,"outputTokens":1031,"cacheReadInputTokens":136591,"cacheCreationInputTokens":4308,"costUSD":0.0824262}}}"#,
        );
        assert_eq!(cont.custo_usd, Some(0.0824262));
        assert_eq!(cont.tokens, Some(6 + 1031 + 136591 + 4308));
        let erro = parse_claude(Path::new("C:\\x"), r#"{"type":"result","is_error":true,"result":"Sem créditos"}"#);
        assert!(erro.falhou);
        assert_eq!(erro.eventos, vec![Evento::Erro { texto: "Sem créditos".into() }]);
    }

    #[test]
    fn codex_json_real_output() {
        let r = juntar(Formato::CodexJson, Path::new(r"C:\jjphpmy\www\meucliente_site"), &fixture("codex.jsonl"));
        assert_eq!(r.sessao.as_deref(), Some("01a22379-5d32-76e3-adfd-79b2482169a8"));
        assert!(matches!(&r.eventos[0], Evento::Texto { .. }));
        assert!(matches!(&r.eventos[1], Evento::Acao { texto } if texto.starts_with("Rodou `") && texto.contains("index.php")));
        assert!(matches!(r.eventos.last(), Some(Evento::Texto { texto }) if texto.contains("ola")));
        assert_eq!(r.tokens, Some(27590 + 80));
        let f = parse_codex(
            Path::new(r"C:\w\p"),
            r#"{"type":"item.completed","item":{"type":"file_change","changes":[{"path":"C:\\w\\p\\src\\a.php","kind":"update"},{"path":"C:\\w\\p\\b.php","kind":"add"}]}}"#,
        );
        assert_eq!(f.eventos, vec![Evento::Acao { texto: "Editou `src/a.php`".into() }, Evento::Acao { texto: "Criou `b.php`".into() }]);
        assert!(parse_codex(Path::new("C:\\x"), r#"{"type":"turn.failed","error":{"message":"falhou"}}"#).falhou);
    }

    #[test]
    fn text_adapter_strips_ansi() {
        assert_eq!(sem_ansi("\x1b[1;32mok\x1b[0m e \x1b]0;titulo\x07fim\r"), "ok e fim");
        let r = parse_linha(Formato::Texto, Path::new("C:\\x"), "\x1b[31merro\x1b[0m");
        assert_eq!(r.eventos, vec![Evento::Texto { texto: "erro\n".into() }]);
    }

    #[test]
    fn ollama_variants_use_the_base_cli_with_a_local_model() {
        let mut cfg = Config::default();
        assert!(argumentos(&cfg, "claude-ollama", Modo::Planejar, None).unwrap_err().contains("Escolha o modelo"));
        cfg.settings.ollama_modelo = "qwen3-coder:30b".into();
        assert_eq!(modos(&cfg, "claude-ollama"), modos(&cfg, "claude"));
        assert_eq!(modos(&cfg, "codex-ollama"), vec![Modo::Planejar, Modo::Comandos]);
        let (a, f) = argumentos(&cfg, "claude-ollama", Modo::Editar, None).unwrap();
        assert_eq!(f, Formato::ClaudeStream);
        assert!(a.windows(2).any(|w| w == ["--model", "qwen3-coder:30b"]) && a.contains(&"--restricted".to_string()));
        let (a, _) = argumentos_com(&cfg, "claude-ollama", Modo::Planejar, None, &[PathBuf::from(r"C:\w")]).unwrap();
        assert!(a.windows(2).any(|w| w == ["--add-dir", r"C:\w"]));
        let (a, f) = argumentos(&cfg, "codex-ollama", Modo::Comandos, Some("01a22379-5d32-76e3-adfd-79b2482169a8")).unwrap();
        assert_eq!(f, Formato::CodexJson);
        assert_eq!(&a[..2], ["exec", "resume"]);
        assert!(a.windows(2).any(|w| w == ["-c", "model_provider=ollama"]) && a.windows(2).any(|w| w == ["-m", "qwen3-coder:30b"]));
        assert_eq!(a.last().map(String::as_str), Some("-"));
        // As CLIs normais não recebem modelo.
        let (a, _) = argumentos(&cfg, "claude", Modo::Planejar, None).unwrap();
        assert!(!a.contains(&"--model".to_string()));
        // Modelo escolhido na tela: validado antes de tudo.
        let base = temp("modelo-invalido");
        fs::create_dir_all(&base).unwrap();
        let mut p = pedido("claude-ollama", Path::new("x.exe"), &base, "x");
        p.modelo = Some("x&calc".into());
        assert!(iniciar(&cfg, &Layout { base: base.join("jj") }, p, true, Arc::new(|_| {})).unwrap_err().contains("inválido"));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn modes_and_arguments_per_cli() {
        let mut cfg = Config::default();
        cfg.ia_personalizadas.push(CliPersonalizada { id: "minha".into(), nome: "Minha".into(), exe: "minha".into(), args: vec![], args_auto: Some(vec!["--auto".into()]) });
        cfg.ia_personalizadas.push(CliPersonalizada { id: "so-terminal".into(), nome: "T".into(), exe: "t".into(), args: vec![], args_auto: None });
        assert_eq!(modos(&cfg, "codex"), vec![Modo::Planejar, Modo::Comandos]);
        assert_eq!(modos(&cfg, "minha"), vec![Modo::Comandos]);
        assert!(modos(&cfg, "so-terminal").is_empty());
        assert!(modos(&cfg, "gemini").is_empty());

        let (a, f) = argumentos(&cfg, "claude", Modo::Planejar, None).unwrap();
        assert_eq!(f, Formato::ClaudeStream);
        assert!(a.windows(2).any(|w| w == ["--permission-mode", "plan"]));
        let (a, _) = argumentos(&cfg, "claude", Modo::Editar, None).unwrap();
        assert!(a.contains(&"--restricted".to_string()) && a.contains(&"acceptEdits".to_string()));
        let (a, _) = argumentos(&cfg, "claude", Modo::Comandos, Some("20052be1-6914-4541-a2f7-40178ed73298")).unwrap();
        assert!(!a.contains(&"--restricted".to_string()));
        assert!(a.windows(2).any(|w| w == ["--resume", "20052be1-6914-4541-a2f7-40178ed73298"]));

        assert!(argumentos(&cfg, "codex", Modo::Editar, None).is_err());
        let (a, f) = argumentos(&cfg, "codex", Modo::Planejar, None).unwrap();
        assert_eq!(f, Formato::CodexJson);
        assert_eq!(a.first().map(String::as_str), Some("exec"));
        assert!(a.contains(&"sandbox_mode=\"read-only\"".to_string()));
        assert_eq!(a.last().map(String::as_str), Some("-"));
        let (a, _) = argumentos(&cfg, "codex", Modo::Comandos, Some("01a22379-5d32-76e3-adfd-79b2482169a8")).unwrap();
        assert_eq!(&a[..2], ["exec", "resume"]);
        assert!(a.contains(&"sandbox_mode=\"workspace-write\"".to_string()));

        let (a, _) = argumentos_com(&cfg, "claude", Modo::Planejar, None, &[PathBuf::from(r"C:\w\b c")]).unwrap();
        assert!(a.windows(2).any(|w| w == ["--add-dir", r"C:\w\b c"]));
        assert!(argumentos_com(&cfg, "codex", Modo::Planejar, None, &[PathBuf::from(r"C:\w")]).is_err());
        let plano = parse_claude(Path::new(r"C:\w"), r##"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"ExitPlanMode","input":{"plan":"# Plano"}}]}}"##);
        assert_eq!(plano.eventos[1], Evento::Texto { texto: "# Plano".into() });
        // Só um UUID entra nos argumentos.
        assert!(argumentos(&cfg, "claude", Modo::Planejar, Some("x & calc")).is_err());
        assert!(argumentos(&cfg, "minha", Modo::Planejar, None).is_err());
        assert_eq!(argumentos(&cfg, "minha", Modo::Comandos, None).unwrap().0, vec!["--auto"]);
    }

    #[test]
    fn history_keeps_last_runs_outside_the_project() {
        let base = temp("hist");
        let layout = Layout { base: base.clone() };
        let pasta = "meucliente/sistema/backend";
        let dir = pasta_hist(&layout, pasta);
        assert!(dir.ends_with("meucliente%2Fsistema%2Fbackend"));
        for i in 0..(RETENCAO + 3) {
            let id = format!("{:020x}", i);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join(format!("{id}.log")), "x").unwrap();
            registrar(&layout, pasta, &Registro { run_id: id, status: "ok".into(), ..Default::default() }).unwrap();
        }
        let h = historico(&layout, pasta);
        assert_eq!(h.len(), RETENCAO);
        assert_eq!(h[0].run_id, format!("{:020x}", 3));
        assert!(!dir.join(format!("{:020x}.log", 0)).exists());
        assert!(dir.join(format!("{:020x}.log", 3)).exists());
        assert!(registro(&layout, pasta, "../../x").is_err());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn name_status_z_keeps_odd_names() {
        let m = parse_name_status_z("M\0a\tb \"c\".php\0A\0src/ção.php\0");
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].caminho, "a\tb \"c\".php");
        assert_eq!((m[1].status.as_str(), m[1].caminho.as_str()), ("A", "src/ção.php"));
    }

    #[test]
    fn folder_key_ignores_case() {
        assert_eq!(chave("MeuCliente/Backend"), chave("meucliente/backend"));
        let layout = Layout { base: PathBuf::from(r"C:\x") };
        assert_eq!(pasta_hist(&layout, "Foo"), pasta_hist(&layout, "foo"));
        let _r = {
            trava(reservas()).insert(chave("Reservada-Teste"));
            Reserva(chave("Reservada-Teste"))
        };
        assert!(ocupada("reservada-teste"));
        drop(_r);
        assert!(!ocupada("reservada-teste"));
    }

    #[test]
    fn long_lines_are_cut() {
        let dados = format!("{}\ncurta\n", "x".repeat(5000));
        let mut br = BufReader::new(dados.as_bytes());
        let mut buf = Vec::new();
        assert!(ler_linha(&mut br, &mut buf, 100));
        assert_eq!(buf.len(), 100);
        buf.clear();
        assert!(ler_linha(&mut br, &mut buf, 100));
        assert_eq!(buf, b"curta\n");
        buf.clear();
        assert!(!ler_linha(&mut br, &mut buf, 100));
    }

    #[test]
    fn recent_runs_and_templates() {
        let base = temp("recentes");
        let layout = Layout { base: base.clone() };
        registrar(&layout, "a", &Registro { run_id: format!("{:020x}", 1), pasta: "a".into(), data: 10, ..Default::default() }).unwrap();
        registrar(&layout, "b/c", &Registro { run_id: format!("{:020x}", 2), pasta: "b/c".into(), data: 20, ..Default::default() }).unwrap();
        let r = recentes(&layout, 10);
        assert_eq!(r.iter().map(|r| r.pasta.as_str()).collect::<Vec<_>>(), vec!["b/c", "a"]);
        assert_eq!(recentes(&layout, 1).len(), 1);
        let m = vec![Modelo { nome: "Revisar segurança".into(), texto: "Revise a segurança deste módulo.".into() }];
        salvar_modelos(&layout, &m).unwrap();
        assert_eq!(modelos_salvos(&layout), m);
        assert!(salvar_modelos(&layout, &[Modelo { nome: " ".into(), texto: "x".into() }]).is_err());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn warns_about_files_changed_outside_the_ai() {
        assert_eq!(caminho_editado("Editou `src/A.php`").as_deref(), Some("src/a.php"));
        assert_eq!(caminho_editado("Criou `b ç.php`").as_deref(), Some("b ç.php"));
        assert_eq!(caminho_editado("Editou `./src//A.php`").as_deref(), Some("src/a.php"));
        assert!(caminho_editado("Leu `a.php`").is_none());
        assert!(caminho_editado("Rodou `npm test`").is_none());
        let tocados: std::collections::HashSet<String> = ["src/a.php".to_string()].into();
        let m = |c: &str| Mudanca { status: "M".into(), caminho: c.into(), antigo: None };
        let arquivos = vec![m("src/A.php"), m("README.md")];
        assert_eq!(alterados_fora(Modo::Editar, &arquivos, &tocados), vec!["README.md"]);
        assert!(alterados_fora(Modo::Comandos, &arquivos, &tocados).is_empty());
    }

    #[test]
    fn needs_confirmation() {
        assert!(precisa_confirmar(Modo::Planejar, false).is_none());
        assert!(precisa_confirmar(Modo::Editar, true).is_none());
        assert!(precisa_confirmar(Modo::Editar, false).is_some());
        assert!(precisa_confirmar(Modo::Comandos, true).is_some());
    }

    fn git_exe() -> PathBuf {
        let cfg = crate::config::Config::load();
        git::find(&cfg).expect("git")
    }

    fn g(git: &Path, dir: &Path, args: &[&str]) -> String {
        let out = Command::new(git).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "core.autocrlf=false"]).args(args).current_dir(dir).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// Ponto de restauração e Desfazer num repositório temporário (git real).
    #[test]
    #[ignore]
    fn live_ia_snapshot_and_undo() {
        let git = git_exe();
        let dir = temp("snap");
        g(&git, &dir, &["init", "-q"]);
        fs::write(dir.join(".gitignore"), ".env\n").unwrap();
        fs::write(dir.join("a.php"), "a original\n").unwrap();
        fs::write(dir.join("b.php"), "b original\n").unwrap();
        fs::write(dir.join("d.php"), "d original\n").unwrap();
        fs::write(dir.join(".env"), "SENHA=1\n").unwrap();
        g(&git, &dir, &["add", "-A"]);
        g(&git, &dir, &["commit", "-qm", "inicial"]);
        // Alteração do usuário antes da IA (não pode ser desfeita junto) e uma no índice real.
        fs::write(dir.join("d.php"), "d do usuario\n").unwrap();
        fs::write(dir.join("novo-usuario.php"), "meu\n").unwrap();
        g(&git, &dir, &["add", "novo-usuario.php"]);
        let indice_antes = g(&git, &dir, &["diff", "--cached", "--name-status"]);

        let idx = dir.parent().unwrap().join(format!("jjphpmy-ia-idx-{}", std::process::id()));
        // Objetos do ponto de restauração fora do .git do projeto (o git gc não os apaga).
        let objetos = dir.parent().unwrap().join(format!("jjphpmy-ia-obj-{}", std::process::id()));
        definir_objetos(objetos.clone());
        let antes = snapshot(&git, &dir, &idx).unwrap();
        let sem_alternativos = Command::new(&git).args(["cat-file", "-e", &antes]).current_dir(&dir).output().unwrap();
        assert!(!sem_alternativos.status.success(), "a árvore não deveria estar no .git do projeto");
        // A "IA": edita a, apaga b, cria c (numa subpasta) e mexe no .env (ignorado).
        fs::write(dir.join("a.php"), "a da IA\n").unwrap();
        fs::remove_file(dir.join("b.php")).unwrap();
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join("src").join("c ç.php"), "c da IA\n").unwrap();
        fs::write(dir.join(".env"), "SENHA=2\n").unwrap();
        let depois = snapshot(&git, &dir, &idx).unwrap();
        assert!(!idx.exists());

        let m = mudancas(&git, &dir, &antes, &depois).unwrap();
        let lista: Vec<(String, String)> = m.iter().map(|m| (m.status.clone(), m.caminho.clone())).collect();
        assert_eq!(lista, vec![("M".into(), "a.php".into()), ("D".into(), "b.php".into()), ("A".into(), "src/c ç.php".into())]);
        let d = diff(&git, &dir, &antes, &depois, "a.php", false).unwrap();
        assert!(d.texto.contains("-a original") && d.texto.contains("+a da IA"));
        // Curinga não vira pathspec (traria o .env sem máscara); só arquivos da lista.
        assert!(diff(&git, &dir, &antes, &depois, "*", false).is_err());
        assert!(diff(&git, &dir, &antes, &depois, "d.php", false).is_err());

        // Arquivo mexido depois da IA: o Desfazer recusa (não perde esse trabalho).
        fs::write(dir.join("a.php"), "a mexido depois\n").unwrap();
        assert!(desfazer(&git, &dir, &antes, &depois, None).unwrap_err().contains("a.php"));
        fs::write(dir.join("a.php"), "a da IA\n").unwrap();
        // Desfazer só um arquivo, depois o resto.
        assert_eq!(desfazer(&git, &dir, &antes, &depois, Some(&["a.php".to_string(), "fora.php".to_string()])).unwrap(), vec!["a.php"]);
        assert_eq!(fs::read_to_string(dir.join("a.php")).unwrap().replace("\r\n", "\n"), "a original\n");
        assert!(!dir.join("b.php").exists());
        desfazer(&git, &dir, &antes, &depois, None).unwrap();
        assert_eq!(fs::read_to_string(dir.join("b.php")).unwrap().replace("\r\n", "\n"), "b original\n");
        assert!(!dir.join("src").join("c ç.php").exists());
        // O que já era do usuário continua, o ignorado não volta, e o índice real não mudou.
        assert_eq!(fs::read_to_string(dir.join("d.php")).unwrap(), "d do usuario\n");
        assert_eq!(fs::read_to_string(dir.join(".env")).unwrap(), "SENHA=2\n");
        assert_eq!(g(&git, &dir, &["diff", "--cached", "--name-status"]), indice_antes);
        // O git gc do projeto não afeta os pontos de restauração.
        g(&git, &dir, &["gc", "--prune=now", "--quiet"]);
        assert_eq!(mudancas(&git, &dir, &antes, &depois).unwrap().len(), 3);
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&objetos);
    }

    fn cfg_falsa(id: &str, exe: &Path) -> Config {
        let mut cfg = Config::default();
        cfg.ia_personalizadas.push(CliPersonalizada { id: id.into(), nome: id.into(), exe: exe.display().to_string(), args: vec![], args_auto: Some(vec![]) });
        cfg
    }

    fn pedido(id: &str, exe: &Path, dir: &Path, orientacao: &str) -> Pedido {
        Pedido {
            pasta: format!("teste-{id}"),
            dir: dir.to_path_buf(),
            cli: id.into(),
            cli_nome: id.into(),
            versao: None,
            exe: exe.to_path_buf(),
            modo: Modo::Comandos,
            orientacao: orientacao.into(),
            continuar: false,
            git: None,
            env: vec![],
            max_execucoes: 10,
            timeout: Duration::from_secs(60),
            extras: vec![],
            modelo: None,
        }
    }

    /// Liga um canal e espera o evento de fim.
    fn esperar_fim(run_id: &str, limite: Duration) -> Vec<Evento> {
        let recebidos = Arc::new(Mutex::new(Vec::new()));
        let r = recebidos.clone();
        anexar(run_id, Box::new(move |ev| {
            r.lock().unwrap_or_else(|e| e.into_inner()).extend(ev);
            true
        }))
        .unwrap();
        let comeco = Instant::now();
        while comeco.elapsed() < limite {
            if recebidos.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|e| matches!(e, Evento::Fim { .. })) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let v = recebidos.lock().unwrap_or_else(|e| e.into_inner()).clone();
        v
    }

    /// A orientação chega intacta pelo stdin e nada dela é executado.
    #[cfg(windows)]
    #[test]
    fn prompt_goes_through_stdin_untouched() {
        let base = temp("stdin");
        let proj = base.join("proj");
        fs::create_dir_all(&proj).unwrap();
        let exe = base.join("cli falsa.cmd");
        fs::write(&exe, "@echo off\r\nfindstr \"^\" > \"%~dp0recebido.txt\"\r\necho pronto\r\n").unwrap();
        let orientacao = "Revise & del /q *\r\n| calc\r\n%PATH% \"aspas\" ^ !x! > saida.txt\r\n";
        let cfg = cfg_falsa("falsa", &exe);
        let layout = Layout { base: base.join("jj") };
        let avisos = Arc::new(Mutex::new(0));
        let a = avisos.clone();
        let id = iniciar(&cfg, &layout, pedido("falsa", &exe, &proj, orientacao), true, Arc::new(move |_| *a.lock().unwrap_or_else(|e| e.into_inner()) += 1)).unwrap();
        let ev = esperar_fim(&id, Duration::from_secs(30));
        assert!(ev.contains(&Evento::Texto { texto: "pronto\n".into() }), "{ev:?}");
        assert!(matches!(ev.last(), Some(Evento::Fim { status, .. }) if status == "ok"), "{ev:?}");
        assert_eq!(fs::read_to_string(base.join("recebido.txt")).unwrap(), orientacao);
        assert!(!proj.join("saida.txt").exists());
        assert!(*avisos.lock().unwrap_or_else(|e| e.into_inner()) >= 2);
        let h = historico(&layout, "teste-falsa");
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].orientacao, orientacao);
        assert!(pasta_hist(&layout, "teste-falsa").join(format!("{id}.log")).exists());
        // Confirmação obrigatória no modo "comandos".
        assert!(iniciar(&cfg, &layout, pedido("falsa", &exe, &proj, "x"), false, Arc::new(|_| {})).is_err());
        let _ = fs::remove_dir_all(&base);
    }

    /// "Claude Code + Ollama" e "Codex + Ollama" de verdade, com um Ollama já
    /// rodando em JJ_OLLAMA_PORTA e o modelo JJ_OLLAMA_MODELO baixado (o script
    /// .claude\scripts\ferramentas\teste-ollama.py prepara os dois). Não gasta a conta.
    #[test]
    #[ignore]
    fn live_ia_ollama() {
        let porta: u16 = std::env::var("JJ_OLLAMA_PORTA").expect("JJ_OLLAMA_PORTA").parse().unwrap();
        let mut cfg = crate::config::Config::load();
        cfg.services.iter_mut().find(|s| s.id == "ollama").expect("serviço ollama").port = porta;
        cfg.settings.ollama_modelo = std::env::var("JJ_OLLAMA_MODELO").expect("JJ_OLLAMA_MODELO");
        let real = Layout::system();
        let d = super::super::ia::clis(&cfg, &real, false);
        for id in ["claude-ollama", "codex-ollama"] {
            let cli = d.clis.iter().find(|c| c.id == id && c.instalada).unwrap_or_else(|| panic!("{id} disponível"));
            let base = temp(id);
            let proj = base.join("meucliente_site");
            fs::create_dir_all(&proj).unwrap();
            fs::write(proj.join("index.php"), "<?php\necho 'ola';\n").unwrap();
            let layout = Layout { base: base.join("jj") };
            let mut p = pedido(id, Path::new(cli.caminho.as_deref().unwrap()), &proj, "Responda só com a palavra: pronto");
            p.modo = Modo::Planejar;
            p.timeout = Duration::from_secs(600);
            p.env = crate::services::child_env(&cfg, &real);
            let run = iniciar(&cfg, &layout, p, false, Arc::new(|_| {})).unwrap();
            let ev = esperar_fim(&run, Duration::from_secs(600));
            println!("--- {id} ---\n{ev:#?}");
            assert!(ev.iter().any(|e| matches!(e, Evento::Texto { .. })), "{id}: sem resposta");
            assert!(matches!(ev.last(), Some(Evento::Fim { status, custo_usd: Some(c), .. }) if status == "ok" && *c == 0.0), "{id}: {:?}", ev.last());
            let _ = fs::remove_dir_all(&base);
        }
        // Sem o serviço no ar: erro claro, antes de rodar a CLI.
        cfg.services.iter_mut().find(|s| s.id == "ollama").unwrap().port = 1;
        let cli = d.clis.iter().find(|c| c.id == "claude-ollama").unwrap();
        let base = temp("sem-ollama");
        fs::create_dir_all(&base).unwrap();
        let p = pedido("claude-ollama", Path::new(cli.caminho.as_deref().unwrap()), &base, "x");
        let erro = iniciar(&cfg, &Layout { base: base.join("jj") }, Pedido { modo: Modo::Planejar, ..p }, false, Arc::new(|_| {})).unwrap_err();
        assert!(erro.contains("não está rodando"), "{erro}");
        let _ = fs::remove_dir_all(&base);
    }

    /// Claude Code de verdade pelo motor: modo planejar e depois "continuar"
    /// (gasta poucos tokens da conta do usuário). Precisa do Claude instalado.
    #[test]
    #[ignore]
    fn live_ia_claude() {
        let cfg = crate::config::Config::load();
        let real = Layout::system();
        let d = super::super::ia::clis(&cfg, &real, false);
        let cli = d.clis.iter().find(|c| c.id == "claude" && c.instalada).expect("Claude Code instalado");
        let base = temp("claude");
        let proj = base.join("meucliente_site");
        fs::create_dir_all(&proj).unwrap();
        fs::write(proj.join("index.php"), "<?php\necho 'ola';\n").unwrap();
        let layout = Layout { base: base.join("jj") };
        let mut p = pedido("claude", Path::new(cli.caminho.as_deref().unwrap()), &proj, "Leia index.php e responda em uma frase curta o que ele faz.");
        p.cli = "claude".into();
        p.modo = Modo::Planejar;
        p.timeout = Duration::from_secs(300);
        let id = iniciar(&cfg, &layout, p, false, Arc::new(|_| {})).unwrap();
        let ev = esperar_fim(&id, Duration::from_secs(300));
        println!("{ev:#?}");
        assert!(ev.iter().any(|e| matches!(e, Evento::Acao { texto } if texto == "Leu `index.php`")));
        assert!(matches!(ev.last(), Some(Evento::Fim { status, custo_usd: Some(_), .. }) if status == "ok"));
        let sessao = historico(&layout, "teste-claude")[0].sessao.clone().expect("sessão");

        let mut p = pedido("claude", Path::new(cli.caminho.as_deref().unwrap()), &proj, "Repita a frase anterior em inglês.");
        p.cli = "claude".into();
        p.modo = Modo::Planejar;
        p.continuar = true;
        p.timeout = Duration::from_secs(300);
        let id = iniciar(&cfg, &layout, p, false, Arc::new(|_| {})).unwrap();
        let ev = esperar_fim(&id, Duration::from_secs(300));
        println!("{ev:#?}");
        assert!(ev.iter().any(|e| matches!(e, Evento::Aviso { texto } if texto.contains(&sessao[..8]))));
        assert!(matches!(ev.last(), Some(Evento::Fim { status, .. }) if status == "ok"));
        let _ = fs::remove_dir_all(&base);
    }

    /// Parar encerra a CLI e o processo que ela criou (Job Object); 1 por projeto.
    #[cfg(windows)]
    #[test]
    fn stop_kills_the_whole_tree() {
        let base = temp("parar");
        let proj = base.join("proj");
        fs::create_dir_all(&proj).unwrap();
        let exe = base.join("lenta.cmd");
        fs::write(
            &exe,
            "@echo off\r\nstart /b cmd /c \"ping -n 4 127.0.0.1 >nul & echo vivo> \"%~dp0neto.txt\"\"\r\necho comecou\r\nping -n 30 127.0.0.1 >nul\r\necho fim> \"%~dp0filho.txt\"\r\n",
        )
        .unwrap();
        let cfg = cfg_falsa("lenta", &exe);
        let layout = Layout { base: base.join("jj") };
        let id = iniciar(&cfg, &layout, pedido("lenta", &exe, &proj, "x"), true, Arc::new(|_| {})).unwrap();
        assert!(ativas().iter().any(|a| a.run_id == id));
        let outra = iniciar(&cfg, &layout, pedido("lenta", &exe, &proj, "y"), true, Arc::new(|_| {}));
        assert!(outra.unwrap_err().contains("Já há uma IA"));
        std::thread::sleep(Duration::from_millis(800));
        parar(&id).unwrap();
        let ev = esperar_fim(&id, Duration::from_secs(20));
        assert!(matches!(ev.last(), Some(Evento::Fim { status, .. }) if status == "parado"), "{ev:?}");
        std::thread::sleep(Duration::from_secs(5));
        assert!(!base.join("neto.txt").exists(), "o processo neto continuou rodando");
        assert!(!base.join("filho.txt").exists());
        assert!(!ativas().iter().any(|a| a.run_id == id));
        let _ = fs::remove_dir_all(&base);
    }
}
