//! Varredura dos projetos de www: stack, tamanho, linguagens e resumo do git.
//! Grava `cache\painel\projetos.json` (escrita atômica). É incremental: um
//! projeto só é varrido de novo se o HEAD, o `git status` ou o mtime da pasta
//! mudarem, ou se a última varredura dele tiver mais de 24 h.

use super::git::{self, Alteracoes};
use crate::confgen::Layout;
use crate::config::Config;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

const DAY: i64 = 86_400;
const WEEK: i64 = 7 * DAY;
/// Limite de arquivos contados por projeto; acima disso, `truncado`.
pub const MAX_FILES: u32 = 20_000;
/// Pastas que não entram na contagem de arquivos e tamanho.
const SKIP_DIRS: [&str; 3] = [".git", "vendor", "node_modules"];
const THREADS: usize = 4;

/// Uma varredura por vez (a segunda espera e já encontra o cache novo).
static SCAN_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Painel {
    pub gerado_em: i64,
    /// Document Root varrido (trocou: o cache não vale mais).
    pub www: String,
    pub resumo: Resumo,
    pub projetos: Vec<Projeto>,
    /// Famílias de projetos semelhantes (automáticas e manuais).
    pub familias: Vec<super::similar::Familia>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Resumo {
    pub total: u32,
    pub com_git: u32,
    pub commits7d: u32,
    pub commits30d: u32,
    pub sujos: u32,
    pub parados90d: u32,
    pub familias: u32,
    /// 12 semanas, da mais antiga para a atual.
    pub semanas: Vec<Semana>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Semana {
    pub inicio: i64,
    pub por_projeto: BTreeMap<String, u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Projeto {
    pub pasta: String,
    pub host: String,
    pub url: String,
    pub https_url: Option<String>,
    pub caminho: String,
    pub stack: Vec<String>,
    pub stack_detalhe: BTreeMap<String, Option<String>>,
    pub banco: Option<String>,
    pub tamanho_bytes: u64,
    pub arquivos: u32,
    pub linguagens: Vec<Linguagem>,
    pub git: GitInfo,
    pub modificado_em: i64,
    pub parado90d: bool,
    pub tem_readme: bool,
    pub tem_claude_md: bool,
    pub tem_docs: bool,
    /// Id da família (ver `Painel.familias`).
    pub familia: Option<String>,
    pub semelhantes: Vec<super::similar::Semelhante>,
    pub truncado: bool,
    /// Marcada pelo usuário como "não é projeto": aparece só na lista para
    /// desmarcar, sem varredura e fora do resumo.
    pub nao_projeto: bool,
    /// HEAD | hash do status | mtime da pasta: se não mudar, reaproveita.
    pub chave: String,
    pub varrido_em: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Linguagem {
    pub nome: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GitInfo {
    pub tem: bool,
    pub branch: Option<String>,
    /// Só host e caminho, sem credenciais.
    pub remoto: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub alteracoes: Alteracoes,
    pub ultimo_commit: Option<UltimoCommit>,
    pub primeiro_commit: Option<i64>,
    pub total_commits: u32,
    /// Commits por semana (12 semanas, a última é a atual).
    pub semanas12: Vec<u32>,
    pub commits7d: u32,
    pub commits30d: u32,
    /// Commits iniciais (para "Mesma origem" na etapa de semelhança).
    pub raizes: Vec<String>,
    /// Datas dos commits dos últimos 84 dias (base de semanas12/7d/30d).
    pub datas: Vec<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UltimoCommit {
    pub hash: String,
    pub msg: String,
    pub autor: String,
    pub data: i64,
}

/// O que varrer de novo mesmo sem mudança.
pub enum Forcar {
    Nada,
    Todos,
    Pasta(String),
}

pub fn cache_file(layout: &Layout) -> PathBuf {
    super::cache_dir(layout).join("projetos.json")
}

/// Lê o cache, se existir, for válido e for do Document Root atual.
pub fn load(layout: &Layout, cfg: &Config) -> Option<Painel> {
    let p: Painel = serde_json::from_slice(&fs::read(cache_file(layout)).ok()?).ok()?;
    (p.www == crate::confgen::fwd(&cfg.settings.document_root)).then_some(p)
}



/* ---------- Stack ---------- */

fn read_json(path: &Path) -> Option<serde_json::Value> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// Valor de `chave=` num arquivo .env (sem aspas).
fn env_value(path: &Path, key: &str) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    text.lines().find_map(|l| {
        let (k, v) = l.trim().split_once('=')?;
        (k.trim() == key).then(|| v.trim().trim_matches(['"', '\'']).to_lowercase()).filter(|v| !v.is_empty())
    })
}

/// Stack (laravel, symfony, wordpress, vue, react, svelte, node, php, python
/// ou outro), detalhes de versão e o tipo de banco (só o tipo, nunca a senha).
pub fn detect_stack(dir: &Path) -> (Vec<String>, BTreeMap<String, Option<String>>, Option<String>) {
    let mut stack: Vec<String> = Vec::new();
    let mut det: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut add = |s: &str, v: Option<String>, stack: &mut Vec<String>| {
        if !stack.iter().any(|x| x == s) {
            stack.push(s.into());
        }
        if v.is_some() || !det.contains_key(s) {
            det.insert(s.into(), v);
        }
    };
    let composer = read_json(&dir.join("composer.json"));
    if let Some(c) = &composer {
        let req = |name: &str| c["require"][name].as_str().map(str::to_string);
        if c["require"].get("laravel/framework").is_some() {
            add("laravel", req("laravel/framework"), &mut stack);
        }
        if c["require"].get("symfony/framework-bundle").is_some() {
            add("symfony", req("symfony/framework-bundle"), &mut stack);
        }
    }
    if dir.join("wp-includes").is_dir() || dir.join("wp-config.php").is_file() {
        let v = fs::read_to_string(dir.join("wp-includes").join("version.php")).ok().and_then(|t| {
            t.lines()
                .find(|l| l.trim_start().starts_with("$wp_version"))
                .and_then(|l| l.split(['\'', '"']).nth(1).map(str::to_string))
        });
        add("wordpress", v, &mut stack);
    }
    if let Some(p) = read_json(&dir.join("package.json")) {
        let dep = |n: &str| {
            p["dependencies"][n].as_str().or_else(|| p["devDependencies"][n].as_str()).map(str::to_string)
        };
        let mut front = false;
        for (lib, name) in [("vue", "vue"), ("react", "react"), ("svelte", "svelte")] {
            if let Some(v) = dep(lib) {
                add(name, Some(v), &mut stack);
                front = true;
            }
        }
        if !front && stack.is_empty() && composer.is_none() {
            add("node", None, &mut stack);
        }
    }
    if ["requirements.txt", "pyproject.toml", "manage.py"].iter().any(|f| dir.join(f).is_file()) {
        add("python", None, &mut stack);
    }
    // .php na raiz ou um nível abaixo (projetos com o código em `sistema\`, `public\`...).
    let php_in = |d: &Path| {
        fs::read_dir(d).into_iter().flatten().flatten().any(|e| e.file_name().to_string_lossy().to_lowercase().ends_with(".php"))
    };
    let has_php = composer.is_some()
        || php_in(dir)
        || fs::read_dir(dir).into_iter().flatten().flatten().any(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            e.file_type().is_ok_and(|t| t.is_dir()) && !SKIP_DIRS.contains(&n.as_str()) && php_in(&e.path())
        });
    if has_php {
        let v = composer.as_ref().and_then(|c| c["require"]["php"].as_str().map(str::to_string));
        add("php", v, &mut stack);
    }
    if stack.is_empty() {
        add("outro", None, &mut stack);
    }
    let banco = env_value(&dir.join(".env"), "DB_CONNECTION")
        .or_else(|| env_value(&dir.join(".env.example"), "DB_CONNECTION"))
        .or_else(|| stack.iter().any(|s| s == "wordpress").then(|| "mysql".to_string()));
    (stack, det, banco)
}

/* ---------- Arquivos ---------- */

fn language(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "php" | "phtml" => "PHP",
        "js" | "mjs" | "cjs" | "jsx" => "JavaScript",
        "ts" | "tsx" => "TypeScript",
        "vue" => "Vue",
        "svelte" => "Svelte",
        "css" | "scss" | "sass" | "less" => "CSS",
        "html" | "htm" => "HTML",
        "py" => "Python",
        "sql" => "SQL",
        "sh" => "Shell",
        "bat" | "cmd" | "ps1" => "Scripts Windows",
        "java" => "Java",
        "cs" => "C#",
        "go" => "Go",
        "rs" => "Rust",
        _ => return None,
    })
}

#[derive(Debug, Default)]
pub struct Walk {
    pub arquivos: u32,
    pub bytes: u64,
    pub linguagens: Vec<Linguagem>,
    pub mtime: i64,
    pub truncado: bool,
}

/// Conta arquivos, tamanho e linguagens (sem `.git`, `vendor`, `node_modules`).
pub fn walk(dir: &Path) -> Walk {
    let mut w = Walk::default();
    let mut langs: HashMap<&'static str, u64> = HashMap::new();
    let mut stack = vec![dir.to_path_buf()];
    'outer: while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue; // não segue links/junções
            }
            let name = e.file_name().to_string_lossy().to_lowercase();
            if ft.is_dir() {
                if !SKIP_DIRS.contains(&name.as_str()) {
                    stack.push(e.path());
                }
                continue;
            }
            let Ok(meta) = e.metadata() else { continue };
            w.arquivos += 1;
            w.bytes += meta.len();
            w.mtime = w.mtime.max(super::mtime(&meta));
            if let Some(l) = name.rsplit_once('.').and_then(|(_, ext)| language(ext)) {
                *langs.entry(l).or_default() += meta.len();
            }
            if w.arquivos >= MAX_FILES {
                w.truncado = true;
                break 'outer;
            }
        }
    }
    let mut list: Vec<Linguagem> = langs.into_iter().map(|(n, b)| Linguagem { nome: n.into(), bytes: b }).collect();
    list.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.nome.cmp(&b.nome)));
    list.truncate(8);
    w.linguagens = list;
    w
}

fn has_name(dir: &Path, names: &[&str]) -> bool {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| names.contains(&e.file_name().to_string_lossy().to_lowercase().as_str()))
}

/* ---------- Git ---------- */

fn git_info(exe: &Path, dir: &Path, status_text: &str) -> GitInfo {
    let st = git::parse_status(status_text);
    let mut g = GitInfo {
        tem: true,
        branch: st.branch,
        upstream: st.upstream,
        ahead: st.ahead,
        behind: st.behind,
        alteracoes: st.alteracoes,
        ..Default::default()
    };
    let run = |args: &[&str]| git::run(exe, dir, args).unwrap_or_default();
    if let Some(c) = git::parse_log(&run(&["log", "-1", git::LOG_FORMAT, "HEAD", "--"])).into_iter().next() {
        g.ultimo_commit = Some(UltimoCommit { hash: c.curto, msg: c.msg, autor: c.autor, data: c.data });
    }
    g.total_commits = run(&["rev-list", "--count", "HEAD", "--"]).trim().parse().unwrap_or(0);
    for line in run(&["log", "--max-parents=0", "--pretty=format:%H %at", "HEAD", "--"]).lines() {
        if let Some((h, t)) = line.split_once(' ') {
            g.raizes.push(h.to_string());
            let t: i64 = t.trim().parse().unwrap_or(0);
            g.primeiro_commit = Some(g.primeiro_commit.map_or(t, |p| p.min(t)));
        }
    }
    g.remoto = git::run(exe, dir, &["remote", "get-url", "origin"])
        .ok()
        .map(|u| git::clean_remote(&u))
        .filter(|u| !u.is_empty());
    g.datas = run(&["log", "--since=84.days", "--pretty=format:%at", "HEAD", "--"])
        .lines()
        .filter_map(|l| l.trim().parse().ok())
        .collect();
    g
}

/* ---------- Varredura ---------- */

/// Pastas que não são abertas na procura de repositórios em subpastas.
const SKIP_PROCURA: [&str; 6] = ["vendor", "node_modules", "storage", "cache", "uploads", "arquivos"];
/// Limite de pastas olhadas por pasta de www na procura (pastas de uploads enormes).
const MAX_PROCURA: usize = 2000;

/// Repositórios git em subpastas de `dir` (até `MAX_PARTES - 1` níveis), como
/// `meucliente/sistema/backend`. Não entra num repositório achado.
fn git_subpastas(dir: &Path, prefixo: &str, nivel: usize, vistos: &mut usize, out: &mut Vec<String>) {
    let mut entradas: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().collect();
    entradas.sort_by_key(|e| e.file_name());
    for e in entradas {
        if *vistos >= MAX_PROCURA {
            return;
        }
        let Ok(ft) = e.file_type() else { continue };
        let nome = e.file_name().to_string_lossy().to_string();
        if !ft.is_dir() || nome.starts_with('.') || SKIP_PROCURA.contains(&nome.to_lowercase().as_str()) {
            continue;
        }
        *vistos += 1;
        let id = format!("{prefixo}/{nome}");
        if e.path().join(".git").exists() {
            if super::valid_folder(&id).is_ok() {
                out.push(id);
            }
        } else if nivel + 1 < super::MAX_PARTES {
            git_subpastas(&e.path(), &id, nivel + 1, vistos, out);
        }
    }
}

/// Projetos de www, em ordem alfabética: cada pasta e, quando ela não é um
/// repositório git mas tem repositórios dentro (por exemplo `meucliente/sistema/backend`
/// e `meucliente/sistema/frontend`), cada repositório no lugar dela.
pub fn folders(www: &Path) -> Vec<String> {
    let mut list: Vec<String> = Vec::new();
    for e in fs::read_dir(www).into_iter().flatten().flatten() {
        let nome = e.file_name().to_string_lossy().to_string();
        if !e.file_type().is_ok_and(|t| t.is_dir()) || super::ignored_folder(&nome) {
            continue;
        }
        let mut subs = Vec::new();
        if !e.path().join(".git").exists() {
            git_subpastas(&e.path(), &nome, 1, &mut 0, &mut subs);
        }
        if subs.is_empty() {
            list.push(nome);
        } else {
            list.extend(subs);
        }
    }
    list.sort_by_key(|n| n.to_lowercase());
    list
}

fn scan_one(git_exe: Option<&Path>, www: &Path, pasta: &str, prev: Option<&Projeto>, force: bool, now: i64) -> Projeto {
    let dir = www.join(pasta);
    let root_mtime = fs::metadata(&dir).map(|m| super::mtime(&m)).unwrap_or(0);
    let is_git = dir.join(".git").exists();
    let (head, status) = match (git_exe, is_git) {
        (Some(exe), true) => (
            git::run(exe, &dir, &["rev-parse", "HEAD"]).unwrap_or_default().trim().to_string(),
            git::run(exe, &dir, &["status", "--porcelain=v1", "-b"]).unwrap_or_default(),
        ),
        _ => (String::new(), String::new()),
    };
    let status_hash = format!("{:x}", Sha256::digest(status.as_bytes()));
    let chave = format!("{head}|{}|{root_mtime}|{}", &status_hash[..16], git_exe.is_some());
    if let Some(p) = prev.filter(|p| !force && p.chave == chave && now - p.varrido_em < DAY) {
        return p.clone();
    }
    let (stack, stack_detalhe, banco) = detect_stack(&dir);
    let w = walk(&dir);
    let git = match (git_exe, is_git) {
        (Some(exe), true) => git_info(exe, &dir, &status),
        _ => GitInfo { tem: is_git, ..Default::default() },
    };
    Projeto {
        pasta: pasta.to_string(),
        caminho: crate::confgen::fwd(&dir),
        stack,
        stack_detalhe,
        banco,
        tamanho_bytes: w.bytes,
        arquivos: w.arquivos,
        linguagens: w.linguagens,
        git,
        modificado_em: w.mtime.max(root_mtime),
        tem_readme: has_name(&dir, &["readme.md", "readme", "readme.txt"]),
        tem_claude_md: dir.join("CLAUDE.md").is_file(),
        tem_docs: dir.join("docs").is_dir(),
        truncado: w.truncado,
        chave,
        varrido_em: now,
        ..Default::default()
    }
}

/// Recalcula o que depende da data de hoje (semanas, 7/30 dias, parados) e o resumo.
pub fn summarize(painel: &mut Painel, now: i64) {
    let mut r = Resumo {
        semanas: (0..12).map(|i| Semana { inicio: now - (12 - i) * WEEK, ..Default::default() }).collect(),
        ..Default::default()
    };
    for p in &mut painel.projetos {
        if p.nao_projeto {
            continue;
        }
        let g = &mut p.git;
        g.semanas12 = vec![0; 12];
        g.commits7d = 0;
        g.commits30d = 0;
        for &t in &g.datas {
            let age = now - t;
            if !(0..12 * WEEK).contains(&age) {
                continue;
            }
            g.semanas12[11 - (age / WEEK) as usize] += 1;
            g.commits7d += (age < 7 * DAY) as u32;
            g.commits30d += (age < 30 * DAY) as u32;
        }
        let last = g.ultimo_commit.as_ref().map_or(0, |c| c.data).max(p.modificado_em);
        p.parado90d = last < now - 90 * DAY;
        r.total += 1;
        r.com_git += g.tem as u32;
        r.commits7d += g.commits7d;
        r.commits30d += g.commits30d;
        r.sujos += (g.alteracoes.total() > 0) as u32;
        r.parados90d += p.parado90d as u32;
        for (i, n) in g.semanas12.iter().enumerate().filter(|(_, n)| **n > 0) {
            r.semanas[i].por_projeto.insert(p.pasta.clone(), *n);
        }
    }
    r.familias = painel.familias.len() as u32;
    painel.resumo = r;
}

/// Varre www e grava o cache. `progress(feitos, total)` é chamado a cada projeto.
pub fn scan(cfg: &Config, layout: &Layout, forcar: Forcar, progress: &(dyn Fn(usize, usize) + Sync)) -> Result<Painel, String> {
    let _guard = SCAN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let www = PathBuf::from(&cfg.settings.document_root);
    let git_exe = git::find(cfg);
    let prev: HashMap<String, Projeto> =
        load(layout, cfg).map(|p| p.projetos.into_iter().map(|x| (x.pasta.clone(), x)).collect()).unwrap_or_default();
    let list = folders(&www);
    let excluded = super::nao_projetos(layout);
    let is_excluded = |pasta: &str| excluded.iter().any(|p| p.eq_ignore_ascii_case(pasta));
    let now = super::now();
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let prev_hashes = super::similar::load_hashes(layout);
    let out: Mutex<Vec<(Projeto, Option<super::similar::Digital>)>> = Mutex::new(Vec::with_capacity(list.len()));
    std::thread::scope(|s| {
        for _ in 0..THREADS.min(list.len().max(1)) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                let Some(pasta) = list.get(i) else { break };
                let force = match &forcar {
                    Forcar::Nada => false,
                    Forcar::Todos => true,
                    Forcar::Pasta(p) => p == pasta,
                };
                let p = if is_excluded(pasta) {
                    Projeto {
                        pasta: pasta.clone(),
                        caminho: crate::confgen::fwd(www.join(pasta)),
                        nao_projeto: true,
                        varrido_em: now,
                        ..Default::default()
                    }
                } else {
                    scan_one(git_exe.as_deref(), &www, pasta, prev.get(pasta).filter(|p| !p.nao_projeto), force, now)
                };
                // Impressão digital: reaproveitada se o projeto não mudou; senão,
                // refeita reaproveitando os hashes por (tamanho, mtime).
                let digital = (!p.nao_projeto).then(|| {
                    let prev_d = prev_hashes.get(pasta);
                    match prev_d.filter(|d| p.varrido_em != now && d.versao == super::similar::VERSAO) {
                        Some(d) => d.clone(),
                        None => super::similar::fingerprint(&www.join(pasta), prev_d),
                    }
                });
                out.lock().unwrap_or_else(|e| e.into_inner()).push((p, digital));
                progress(done.fetch_add(1, Ordering::SeqCst) + 1, list.len());
            });
        }
    });
    let mut pares = out.into_inner().unwrap_or_default();
    pares.sort_by_key(|(p, _)| p.pasta.to_lowercase());
    let digitais: HashMap<String, super::similar::Digital> =
        pares.iter().filter_map(|(p, d)| d.clone().map(|d| (p.pasta.clone(), d))).collect();
    let mut projetos: Vec<Projeto> = pares.into_iter().map(|(p, _)| p).collect();
    // Endereços dos sites (mudam sem mexer na pasta: porta, SSL, padrão do hostname).
    let sites: HashMap<String, crate::vhosts::Site> =
        crate::vhosts::sites(cfg).into_iter().map(|s| (s.folder.clone(), s)).collect();
    for p in &mut projetos {
        // Projeto em subpasta: o site é o da pasta de cima, no caminho da subpasta.
        let (topo, sub) = p.pasta.split_once('/').map_or((p.pasta.as_str(), ""), |(t, s)| (t, s));
        let s = sites.get(topo);
        let caminho = |u: &String| if sub.is_empty() { u.clone() } else { format!("{u}{sub}/") };
        p.host = s.map(|s| s.host.clone()).unwrap_or_default();
        p.url = s.map(|s| caminho(&s.url)).unwrap_or_default();
        p.https_url = s.and_then(|s| s.https_url.as_ref().map(caminho));
    }
    let mut painel = Painel { gerado_em: now, www: crate::confgen::fwd(&www), projetos, ..Default::default() };
    let hashes = serde_json::to_vec(&digitais).map_err(|e| e.to_string())?;
    super::write_atomic(&super::similar::hashes_file(layout), &hashes)?;
    semelhanca(&mut painel, &digitais, &super::similar::load_familias(layout));
    summarize(&mut painel, now);
    save(layout, &painel)?;
    Ok(painel)
}

fn save(layout: &Layout, painel: &Painel) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(painel).map_err(|e| e.to_string())?;
    super::write_atomic(&cache_file(layout), &json)
}

/// Preenche semelhantes, família de cada projeto e a lista de famílias.
pub fn semelhanca(painel: &mut Painel, digitais: &HashMap<String, super::similar::Digital>, manual: &super::similar::Familias) {
    let vazio = super::similar::Digital::default();
    let entradas: Vec<super::similar::Entrada> = painel
        .projetos
        .iter()
        .filter(|p| !p.nao_projeto)
        .map(|p| super::similar::Entrada {
            pasta: &p.pasta,
            digital: digitais.get(&p.pasta).unwrap_or(&vazio),
            stack: &p.stack,
            raizes: &p.git.raizes,
            remoto: p.git.remoto.as_deref(),
            idade: p.git.primeiro_commit.unwrap_or(p.modificado_em),
        })
        .collect();
    let mut r = super::similar::calcular(&entradas, manual);
    for p in &mut painel.projetos {
        p.semelhantes = r.semelhantes.remove(&p.pasta).unwrap_or_default();
        p.familia = r.familia_de.get(&p.pasta).cloned();
    }
    painel.familias = r.familias;
}

/// Refaz só a semelhança (depois de mudar as famílias à mão), sem varrer de novo.
pub fn recompute(cfg: &Config, layout: &Layout) -> Result<Painel, String> {
    let _guard = SCAN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut painel = load(layout, cfg).ok_or("Ainda não há varredura dos projetos. Clique em Atualizar.")?;
    let digitais = super::similar::load_hashes(layout);
    semelhanca(&mut painel, &digitais, &super::similar::load_familias(layout));
    summarize(&mut painel, super::now());
    save(layout, &painel)?;
    Ok(painel)
}

/* ---------- Detalhe de um projeto ---------- */

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Detalhe {
    pub projeto: Projeto,
    pub readme: Option<String>,
    pub readme_nome: Option<String>,
    /// "composer" e "npm": nome -> versão.
    pub deps: BTreeMap<String, BTreeMap<String, String>>,
    /// "composer" e "npm": nome -> comando.
    pub scripts: BTreeMap<String, BTreeMap<String, String>>,
    pub branches: Vec<String>,
    /// Arquivos que CLIs de IA leem como instruções (CLAUDE.md, AGENTS.md...).
    pub instrucoes: Vec<String>,
}

const README_MAX: u64 = 512 * 1024;

fn json_map(v: &serde_json::Value) -> BTreeMap<String, String> {
    v.as_object()
        .map(|o| {
            o.iter()
                .map(|(k, v)| {
                    let s = match v {
                        serde_json::Value::String(s) => s.clone(),
                        serde_json::Value::Array(a) => {
                            a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(" && ")
                        }
                        other => other.to_string(),
                    };
                    (k.clone(), s)
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn detail(cfg: &Config, projeto: Projeto) -> Detalhe {
    let dir = PathBuf::from(&cfg.settings.document_root).join(&projeto.pasta);
    let mut d = Detalhe::default();
    let readme = ["readme.md", "readme", "readme.txt"].iter().find_map(|want| {
        fs::read_dir(&dir).into_iter().flatten().flatten().find(|e| {
            e.file_name().to_string_lossy().to_lowercase() == *want && e.file_type().is_ok_and(|t| t.is_file())
        })
    });
    if let Some(e) = readme {
        if let Ok(bytes) = fs::read(e.path()) {
            let cut = &bytes[..bytes.len().min(README_MAX as usize)];
            d.readme = Some(String::from_utf8_lossy(cut).into_owned());
            d.readme_nome = Some(e.file_name().to_string_lossy().into_owned());
        }
    }
    if let Some(c) = read_json(&dir.join("composer.json")) {
        d.deps.insert("composer".into(), json_map(&c["require"]));
        d.scripts.insert("composer".into(), json_map(&c["scripts"]));
    }
    if let Some(p) = read_json(&dir.join("package.json")) {
        d.deps.insert("npm".into(), json_map(&p["dependencies"]));
        d.scripts.insert("npm".into(), json_map(&p["scripts"]));
    }
    if projeto.git.tem {
        if let Some(exe) = git::find(cfg) {
            d.branches = git::branches(&exe, &dir);
        }
    }
    d.instrucoes = ["CLAUDE.md", "AGENTS.md", "GEMINI.md"]
        .iter()
        .filter(|f| dir.join(f).is_file())
        .map(|f| f.to_string())
        .collect();
    d.projeto = projeto;
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack_of(name: &str) -> (Vec<String>, BTreeMap<String, Option<String>>, Option<String>) {
        detect_stack(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/painel/stack").join(name))
    }

    #[test]
    fn detects_stacks() {
        let (s, det, banco) = stack_of("laravel");
        assert_eq!(s, ["laravel", "vue", "php"]);
        assert_eq!(det["laravel"].as_deref(), Some("^11.0"));
        assert_eq!(det["php"].as_deref(), Some("^8.2"));
        assert_eq!(banco.as_deref(), Some("mysql"));
        let (s, det, banco) = stack_of("wordpress");
        assert_eq!(s, ["wordpress", "php"]);
        assert_eq!(det["wordpress"].as_deref(), Some("6.8"));
        assert_eq!(banco.as_deref(), Some("mysql"));
        assert_eq!(stack_of("react").0, ["react"]);
        assert_eq!(stack_of("node").0, ["node"]);
        assert_eq!(stack_of("python").0, ["python"]);
        let (s, _, banco) = stack_of("php");
        assert_eq!(s, ["php"]);
        assert_eq!(banco.as_deref(), Some("pgsql"));
        assert_eq!(stack_of("vazio").0, ["outro"]);
    }

    #[test]
    fn git_repos_in_subfolders_become_projects() {
        let www = std::env::temp_dir().join("jjphpmy-painel-subrepos");
        let _ = fs::remove_dir_all(&www);
        for d in ["meucliente/sistema/backend/.git", "meucliente/sistema/frontend/.git", "loja/.git", "loja/pacote/.git", "simples/src", "fundo/a/b/c/d/.git"] {
            fs::create_dir_all(www.join(d)).unwrap();
        }
        // meucliente vira os dois repositórios; loja (já é git) não entra no repositório de dentro;
        // simples continua; fundo/a/b/c/d passa do limite de 3 níveis abaixo.
        assert_eq!(folders(&www), ["fundo", "loja", "meucliente/sistema/backend", "meucliente/sistema/frontend", "simples"]);
        let _ = fs::remove_dir_all(&www);
    }

    #[test]
    fn walk_counts_and_skips_vendor() {
        let dir = std::env::temp_dir().join("jjphpmy-painel-walk");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("vendor").join("lib")).unwrap();
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join("src").join("a.php"), "x".repeat(100)).unwrap();
        fs::write(dir.join("app.js"), "x".repeat(40)).unwrap();
        fs::write(dir.join("vendor").join("lib").join("big.php"), "x".repeat(5000)).unwrap();
        let w = walk(&dir);
        assert_eq!((w.arquivos, w.bytes), (2, 140));
        assert_eq!(w.linguagens[0], Linguagem { nome: "PHP".into(), bytes: 100 });
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn summary_weeks_and_idle() {
        let now = 2_000_000_000;
        let mut p = Painel {
            projetos: vec![
                Projeto {
                    pasta: "ativo".into(),
                    modificado_em: now - DAY,
                    git: GitInfo {
                        tem: true,
                        datas: vec![now - 3600, now - 2 * DAY, now - 10 * DAY, now - 40 * DAY, now - 100 * DAY],
                        alteracoes: Alteracoes { m: 1, ..Default::default() },
                        ..Default::default()
                    },
                    ..Default::default()
                },
                Projeto { pasta: "velho".into(), modificado_em: now - 200 * DAY, ..Default::default() },
                Projeto { pasta: "privado".into(), nao_projeto: true, ..Default::default() },
            ],
            ..Default::default()
        };
        summarize(&mut p, now);
        let g = &p.projetos[0].git;
        assert_eq!((g.commits7d, g.commits30d), (2, 3));
        assert_eq!(g.semanas12[11], 2);
        assert_eq!(g.semanas12.iter().sum::<u32>(), 4); // o de 100 dias fica de fora
        assert_eq!((p.resumo.total, p.resumo.com_git, p.resumo.sujos, p.resumo.parados90d), (2, 1, 1, 1));
        assert!(!p.projetos[0].parado90d && p.projetos[1].parado90d);
        assert_eq!(p.resumo.semanas[11].por_projeto["ativo"], 2);
    }

    /// Grava a varredura do www real em `JJPHPMY_PAINEL_EXPORT` (arquivo), para
    /// testar a interface fora do app. `cargo test export_painel -- --ignored`
    #[test]
    #[ignore]
    fn export_painel() {
        let out = std::env::var("JJPHPMY_PAINEL_EXPORT").expect("defina JJPHPMY_PAINEL_EXPORT");
        let cfg = Config::load();
        let layout = Layout { base: std::env::temp_dir().join("jjphpmy-painel-export") };
        let p = scan(&cfg, &layout, Forcar::Todos, &|_, _| {}).unwrap();
        let d = p.projetos.iter().find(|x| x.git.tem && x.tem_readme).map(|x| detail(&cfg, x.clone()));
        let json = serde_json::json!({ "painel": p, "detalhe": d });
        fs::write(out, serde_json::to_vec(&json).unwrap()).unwrap();
        let _ = fs::remove_dir_all(&layout.base);
    }

    /// Varre o www real deste PC (só leitura), duas vezes: a segunda deve
    /// reaproveitar o cache. Grava o cache numa pasta temporária.
    /// `cargo test live_painel_scan -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_painel_scan() {
        let cfg = Config::load();
        let layout = Layout { base: std::env::temp_dir().join("jjphpmy-painel-scan") };
        let _ = fs::remove_dir_all(&layout.base);
        for round in 1..=2 {
            let t = std::time::Instant::now();
            let p = scan(&cfg, &layout, Forcar::Nada, &|_, _| {}).unwrap();
            println!("varredura {round}: {} projetos em {:.1} s", p.projetos.len(), t.elapsed().as_secs_f32());
            if round == 1 {
                println!("resumo: {:?}", Resumo { semanas: vec![], ..p.resumo.clone() });
                let mut stacks: BTreeMap<&str, u32> = BTreeMap::new();
                for x in &p.projetos {
                    for s in &x.stack {
                        *stacks.entry(s.as_str()).or_default() += 1;
                    }
                }
                println!("stacks: {stacks:?}");
                println!("truncados: {}", p.projetos.iter().filter(|x| x.truncado).count());
                for f in &p.familias {
                    println!("FAMILIA: {} ({} projetos) comuns: {:?}", f.nome, f.projetos.len(), &f.comuns[..f.comuns.len().min(3)]);
                }
                for x in p.projetos.iter().filter(|x| !x.semelhantes.is_empty()).take(6) {
                    let s = &x.semelhantes[0];
                    println!("PAR: {} ~ {} {} {} {:?} {:?}", x.pasta, s.pasta, s.score, s.nivel, s.sinais, &s.amostra[..s.amostra.len().min(3)]);
                }
                let pares: usize = p.projetos.iter().map(|x| x.semelhantes.len()).sum::<usize>() / 2;
                println!("pares semelhantes: {pares}");
            }
        }
        let _ = fs::remove_dir_all(&layout.base);
    }
}

