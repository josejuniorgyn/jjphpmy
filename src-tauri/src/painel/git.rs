//! Git do painel: só leitura e sem rede (nada de fetch/pull/push). Usa o
//! git.exe do pacote ativo do JJPHPMY ou o do PATH. Cada comando roda com os
//! argumentos separados (sem shell), janela oculta e limite de 10 s.

use crate::config::Config;
use crate::installer::hidden;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(10);
/// Teto da saída lida para a memória (o resto é descartado).
const MAX_OUTPUT: u64 = 8 * 1024 * 1024;

/// Opções que valem por cima da configuração do repositório: um projeto de
/// terceiros não pode fazer o painel rodar programas (fsmonitor, diff externo,
/// textconv, protocolo ext) nem disparar manutenção em segundo plano.
const SAFE: [&str; 16] = [
    "-c", "safe.directory=*",
    "-c", "core.quotepath=off",
    "-c", "color.ui=never",
    "-c", "core.fsmonitor=false",
    "-c", "protocol.ext.allow=never",
    "-c", "gc.auto=0",
    "-c", "maintenance.auto=false",
    "-c", "diff.external=",
];

/// Formato do `git log`: cada commit começa com \x1e e os campos vão separados
/// por \x1f (hash, curto, autor, e-mail, data unix, assunto).
pub const LOG_FORMAT: &str = "--pretty=format:%x1e%H%x1f%h%x1f%an%x1f%ae%x1f%at%x1f%s";

/// git.exe do pacote ativo (`bin\git\{versão}\cmd\git.exe`) ou do PATH.
pub fn find(cfg: &Config) -> Option<PathBuf> {
    let own = crate::confgen::active_path(cfg, "git", None).map(|p| p.join("cmd").join("git.exe"));
    if let Some(p) = own.filter(|p| p.exists()) {
        return Some(p);
    }
    std::env::var_os("PATH")
        .and_then(|path| std::env::split_paths(&path).map(|d| d.join("git.exe")).find(|p| p.exists()))
}

/// Roda o git em `dir`. `Ok((código de saída, stdout))`; `Err` só se não
/// conseguir rodar ou passar do tempo.
pub fn run_any(exe: &Path, dir: &Path, args: &[&str]) -> Result<(i32, String), String> {
    run_with(exe, dir, args, &[], None, TIMEOUT)
}

/// Como [`run_any`], com variáveis de ambiente a mais (ex. `GIT_INDEX_FILE`
/// do snapshot da IA), um texto para o stdin e outro limite de tempo.
pub fn run_with(
    exe: &Path,
    dir: &Path,
    args: &[&str],
    env: &[(&str, &std::ffi::OsStr)],
    stdin: Option<Vec<u8>>,
    timeout: Duration,
) -> Result<(i32, String), String> {
    let mut cmd = Command::new(exe);
    cmd.args(SAFE)
        .args(args)
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C")
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut child = hidden(&mut cmd).spawn().map_err(|e| format!("Não foi possível rodar o git: {e}"))?;
    if let (Some(bytes), Some(mut entrada)) = (stdin, child.stdin.take()) {
        std::thread::spawn(move || {
            use std::io::Write;
            let _ = entrada.write_all(&bytes);
        });
    }
    // O cmd\git.exe do Git for Windows abre o git real como filho: o Job Object
    // encerra a árvore inteira no timeout (e se o app fechar).
    let job = crate::services::Job::new()?;
    job.assign(&child);
    // Lê a saída em threads (o git não trava com o buffer cheio), com teto de memória.
    let out = child.stdout.take().ok_or("Sem saída do git.")?;
    let mut err = child.stderr.take().ok_or("Sem saída do git.")?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut v = Vec::new();
        let mut out = out;
        let _ = (&mut out).take(MAX_OUTPUT).read_to_end(&mut v);
        let _ = std::io::copy(&mut out, &mut std::io::sink());
        let _ = tx.send(v);
    });
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut err, &mut std::io::sink());
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() > deadline => {
                job.terminate();
                let _ = child.wait();
                return Err(format!("O git demorou mais de {} s ({}).", timeout.as_secs(), args.first().unwrap_or(&"")));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(3)),
            Err(e) => return Err(e.to_string()),
        }
    };
    // Um neto que herdou a saída pode segurar o pipe: espera pouco e encerra a árvore.
    let out = match rx.recv_timeout(Duration::from_secs(2)) {
        Ok(v) => v,
        Err(_) => {
            job.terminate();
            rx.recv_timeout(Duration::from_secs(2)).unwrap_or_default()
        }
    };
    Ok((status.code().unwrap_or(-1), String::from_utf8_lossy(&out).into_owned()))
}

/// Como [`run_any`], mas erro se o git terminar com código diferente de 0.
pub fn run(exe: &Path, dir: &Path, args: &[&str]) -> Result<String, String> {
    match run_any(exe, dir, args)? {
        (0, out) => Ok(out),
        (code, _) => Err(format!("git {} terminou com código {code}.", args.first().unwrap_or(&""))),
    }
}

/* ---------- Validação do que vem da interface ---------- */

pub fn valid_hash(h: &str) -> Result<(), String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^[0-9a-f]{7,40}$").unwrap());
    re.is_match(h).then_some(()).ok_or_else(|| format!("Commit inválido: {h}"))
}

/// Regras do `git check-ref-format` que importam aqui (aceita `@`, `+`, `#`).
pub fn valid_branch(b: &str) -> Result<(), String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^[^\s~^:?*\[\\\x00-\x1f\x7f]{1,200}$").unwrap());
    let ok = re.is_match(b)
        && !b.contains("..")
        && !b.contains("@{")
        && !b.contains("//")
        && !b.starts_with(['-', '/', '.'])
        && !b.ends_with(['/', '.'])
        && !b.ends_with(".lock");
    ok.then_some(()).ok_or_else(|| format!("Branch inválida: {b}"))
}

/* ---------- Parsers (puros, testados com fixtures) ---------- */

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Commit {
    pub hash: String,
    pub curto: String,
    pub autor: String,
    pub email: String,
    pub data: i64,
    pub msg: String,
    pub arquivos: u32,
    pub mais: u32,
    pub menos: u32,
}

/// Saída de `git log {LOG_FORMAT} [--shortstat]`.
pub fn parse_log(text: &str) -> Vec<Commit> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let stat = RE.get_or_init(|| {
        Regex::new(r"(\d+) files? changed(?:, (\d+) insertions?\(\+\))?(?:, (\d+) deletions?\(-\))?").unwrap()
    });
    text.split('\x1e')
        .filter_map(|chunk| {
            let chunk = chunk.trim_start_matches(['\n', '\r']);
            let (head, rest) = chunk.split_once('\n').unwrap_or((chunk, ""));
            let f: Vec<&str> = head.trim_end_matches('\r').splitn(6, '\x1f').collect();
            if f.len() < 6 || f[0].len() < 7 {
                return None;
            }
            let mut c = Commit {
                hash: f[0].into(),
                curto: f[1].into(),
                autor: f[2].into(),
                email: f[3].into(),
                data: f[4].trim().parse().unwrap_or(0),
                msg: f[5].into(),
                ..Default::default()
            };
            if let Some(cap) = rest.lines().find_map(|l| stat.captures(l)) {
                let n = |i: usize| cap.get(i).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
                (c.arquivos, c.mais, c.menos) = (n(1), n(2), n(3));
            }
            Some(c)
        })
        .collect()
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Alteracoes {
    pub m: u32,
    pub a: u32,
    pub d: u32,
    pub u: u32,
}

impl Alteracoes {
    pub fn total(&self) -> u32 {
        self.m + self.a + self.d + self.u
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Status {
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub alteracoes: Alteracoes,
}

/// Saída de `git status --porcelain=v1 -b`.
pub fn parse_status(text: &str) -> Status {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(ahead|behind) (\d+)").unwrap());
    let mut st = Status::default();
    for line in text.lines() {
        if let Some(h) = line.strip_prefix("## ") {
            let h = h.trim();
            let (names, tracking) = h.split_once(" [").unwrap_or((h, ""));
            if let Some(b) = names.strip_prefix("No commits yet on ").or_else(|| names.strip_prefix("Initial commit on ")) {
                st.branch = Some(b.to_string());
            } else if names.starts_with("HEAD (no branch)") {
                st.branch = None;
            } else {
                let (b, up) = names.split_once("...").unwrap_or((names, ""));
                st.branch = Some(b.to_string());
                st.upstream = (!up.is_empty()).then(|| up.to_string());
            }
            for cap in re.captures_iter(tracking) {
                let n = cap[2].parse().unwrap_or(0);
                if &cap[1] == "ahead" {
                    st.ahead = n;
                } else {
                    st.behind = n;
                }
            }
            continue;
        }
        let code: Vec<char> = line.chars().take(2).collect();
        if code.len() < 2 {
            continue;
        }
        let a = &mut st.alteracoes;
        match (code[0], code[1]) {
            ('?', '?') => a.u += 1,
            ('!', '!') => {}
            (x, y) if x == 'D' || y == 'D' => a.d += 1,
            ('A', _) => a.a += 1,
            _ => a.m += 1,
        }
    }
    st
}

/// URL do remoto só com host e caminho, sem usuário/senha, sem `.git`:
/// `https://user:token@gitlab.com/Jose/App.git` -> `gitlab.com/jose/app`.
pub fn clean_remote(url: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"^(?:[A-Za-z][A-Za-z0-9+.-]*://)?(?:[^@/]+@)?([^/:@]+)(?::\d+)?[:/]+(.+?)(?:\.git)?/*$").unwrap()
    });
    // Tira o "usuário:senha@" antes da regex (a senha pode ter "@" sem escape).
    let t = url.trim();
    let no_auth = match t.split_once("://") {
        Some((scheme, rest)) => {
            let (auth, path) = rest.split_once('/').unwrap_or((rest, ""));
            let host = auth.rsplit_once('@').map_or(auth, |(_, h)| h);
            format!("{scheme}://{host}/{path}")
        }
        None => match t.split_once(':') {
            // Formato scp: usuario@host:caminho
            Some((auth, path)) if !auth.contains(['/', '\\']) && auth.len() > 1 => {
                format!("{}:{path}", auth.rsplit_once('@').map_or(auth, |(_, h)| h))
            }
            _ => t.to_string(),
        },
    };
    let u = no_auth.as_str();
    match re.captures(u) {
        Some(c) if !c[1].contains('\\') => format!("{}/{}", &c[1], &c[2]).to_lowercase(),
        // Remoto local (pasta) ou formato desconhecido: tira qualquer "usuário@".
        _ => u.rsplit('@').next().unwrap_or("").to_lowercase(),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mudanca {
    /// M, A, D, R, C ou T.
    pub status: String,
    pub caminho: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub antigo: Option<String>,
}

/// Saída de `git show --name-status --format= {hash}`.
pub fn parse_name_status(text: &str) -> Vec<Mudanca> {
    text.lines()
        .filter_map(|l| {
            let mut parts = l.split('\t');
            let code = parts.next()?.trim();
            let first = parts.next()?;
            let status = code.chars().next()?.to_string();
            Some(match parts.next() {
                Some(new) => Mudanca { status, caminho: new.into(), antigo: Some(first.into()) },
                None => Mudanca { status, caminho: first.into(), antigo: None },
            })
        })
        .collect()
}

/* ---------- Consultas usadas pelos comandos ---------- */

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaginaCommits {
    pub commits: Vec<Commit>,
    pub tem_mais: bool,
}

/// Commits paginados de `branch` (ou HEAD), com filtro por mensagem e autor.
pub fn commits(
    exe: &Path,
    dir: &Path,
    branch: Option<&str>,
    skip: u32,
    limite: u32,
    busca: Option<&str>,
    autor: Option<&str>,
) -> Result<PaginaCommits, String> {
    let limite = limite.clamp(1, 200);
    let mut args: Vec<String> = vec![
        "log".into(),
        "--no-merges".into(),
        "--no-ext-diff".into(),
        "--no-textconv".into(),
        "--date=unix".into(),
        LOG_FORMAT.into(),
        "--shortstat".into(),
        format!("-n{}", limite + 1),
        format!("--skip={skip}"),
    ];
    let busca = busca.map(str::trim).filter(|t| !t.is_empty());
    let autor = autor.map(str::trim).filter(|a| !a.is_empty());
    // Texto puro (não regex) e sem diferenciar maiúsculas, na mensagem e no autor.
    if busca.is_some() || autor.is_some() {
        args.extend(["-i".into(), "--fixed-strings".into()]);
    }
    if let Some(t) = busca {
        args.push(format!("--grep={t}"));
    }
    if let Some(a) = autor {
        args.push(format!("--author={a}"));
    }
    match branch.filter(|b| !b.is_empty()) {
        Some(b) => {
            valid_branch(b)?;
            args.push(format!("refs/heads/{b}"));
        }
        None => args.push("HEAD".into()),
    }
    args.push("--".into());
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut list = parse_log(&run(exe, dir, &refs)?);
    let tem_mais = list.len() > limite as usize;
    list.truncate(limite as usize);
    Ok(PaginaCommits { commits: list, tem_mais })
}

/// Branches locais.
pub fn branches(exe: &Path, dir: &Path) -> Vec<String> {
    run(exe, dir, &["for-each-ref", "--format=%(refname:short)", "refs/heads"])
        .map(|o| o.lines().map(str::to_string).filter(|l| !l.is_empty()).collect())
        .unwrap_or_default()
}

pub fn commit_files(exe: &Path, dir: &Path, hash: &str) -> Result<Vec<Mudanca>, String> {
    valid_hash(hash)?;
    Ok(parse_name_status(&run(exe, dir, &["show", "--no-ext-diff", "--name-status", "--no-renames", "--format=", hash, "--"])?))
}

#[derive(Debug, Clone, Serialize)]
pub struct Diff {
    pub texto: String,
    pub truncado: bool,
    pub mascarado: bool,
}

pub const DIFF_MAX_LINES: usize = 2000;

/// Diff de um arquivo num commit. Arquivo sensível (.env, chaves) vem com os
/// valores das linhas +/- mascarados, como no visualizador, até `revelar`.
pub fn commit_diff(exe: &Path, dir: &Path, hash: &str, caminho: &str, revelar: bool) -> Result<Diff, String> {
    valid_hash(hash)?;
    let rel = super::valid_rel(caminho)?;
    let out = run(
        exe,
        dir,
        // Caminho literal: "*" ou "?" não podem virar curinga (traria o diff de um .env sem máscara).
        &["--literal-pathspecs", "show", "--no-color", "--no-ext-diff", "--no-textconv", "--no-renames", "--format=", hash, "--", &rel],
    )?;
    Ok(mascarar_diff(&rel, out, revelar))
}

/// Corta o diff em `DIFF_MAX_LINES` e mascara os valores de arquivo sensível
/// (.env, chaves) até `revelar`. Usado nos commits e no resultado da IA.
pub fn mascarar_diff(rel: &str, out: String, revelar: bool) -> Diff {
    let truncado = out.lines().count() > DIFF_MAX_LINES;
    let texto = if truncado { out.lines().take(DIFF_MAX_LINES).collect::<Vec<_>>().join("\n") } else { out };
    let name = rel.rsplit('/').next().unwrap_or(rel);
    if super::files::is_sensitive(name) && !revelar {
        let masked = texto
            .lines()
            .map(|l| match l.chars().next() {
                Some(c @ ('+' | '-' | ' ')) if !l.starts_with("+++") && !l.starts_with("---") => {
                    format!("{c}{}", super::files::mask_named(name, &l[1..]))
                }
                _ => l.to_string(),
            })
            .collect::<Vec<_>>()
            .join("\n");
        return Diff { texto: masked, truncado, mascarado: true };
    }
    Diff { texto, truncado, mascarado: false }
}

/* ---------- Alterações não commitadas (Monitor de IA) ---------- */

/// Saída de `git status --porcelain=v1 -z --untracked-files=all --no-renames`:
/// "XY caminho\0". Status: "?" novo (não versionado), "A", "D" ou "M".
pub fn parse_status_z(text: &str) -> Vec<Mudanca> {
    text.split('\0')
        .filter_map(|e| Some((e.get(..3)?, e.get(3..)?)))
        .filter(|(_, caminho)| !caminho.is_empty())
        .map(|(xy, caminho)| {
            let xy: Vec<char> = xy.chars().collect();
            let status = if xy.contains(&'?') {
                "?"
            } else if xy.contains(&'D') {
                "D"
            } else if xy[0] == 'A' {
                "A"
            } else {
                "M"
            };
            Mudanca { status: status.into(), caminho: caminho.into(), antigo: None }
        })
        .collect()
}

/// Arquivos alterados e novos na pasta (o .gitignore vale).
pub fn alteracoes(exe: &Path, dir: &Path) -> Result<Vec<Mudanca>, String> {
    let out = run(exe, dir, &["status", "--porcelain=v1", "-z", "--untracked-files=all", "--no-renames"])?;
    Ok(parse_status_z(&out))
}

/// Diff de um arquivo alterado contra o último commit. Arquivo novo vem
/// inteiro como "+" (até 1 MB). Só arquivos da lista; caminho literal.
pub fn alteracao_diff(exe: &Path, www: &Path, pasta: &str, dir: &Path, caminho: &str, revelar: bool) -> Result<Diff, String> {
    let rel = super::valid_rel(caminho)?;
    let m = alteracoes(exe, dir)?.into_iter().find(|m| m.caminho == rel).ok_or_else(|| format!("{rel} não tem alterações."))?;
    if m.status == "?" {
        let p = super::resolver(www, pasta, &rel)?;
        // Confere o tamanho antes de ler (um dump ou vídeo novo não vai para a memória).
        let tam = std::fs::metadata(&p).map_err(|e| e.to_string())?.len();
        if tam > 1024 * 1024 {
            return Ok(Diff { texto: format!("(arquivo novo de {tam} bytes: grande demais para mostrar)"), truncado: false, mascarado: false });
        }
        let bytes = std::fs::read(&p).map_err(|e| e.to_string())?;
        if bytes.contains(&0) {
            return Ok(Diff { texto: format!("(arquivo novo binário de {tam} bytes)"), truncado: false, mascarado: false });
        }
        let conteudo = super::files::decode(&bytes, false);
        let texto: String = conteudo.lines().map(|l| format!("+{l}\n")).collect();
        let n = texto.lines().count();
        return Ok(mascarar_diff(&rel, format!("--- /dev/null\n+++ b/{rel}\n@@ -0,0 +1,{n} @@\n{texto}"), revelar));
    }
    let out = run(exe, dir, &["--literal-pathspecs", "diff", "HEAD", "--no-color", "--no-ext-diff", "--no-textconv", "--no-renames", "--", &rel])?;
    Ok(mascarar_diff(&rel, out, revelar))
}

/* ---------- Estatísticas (aba Gráficos) ---------- */

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Mes {
    /// "AAAA-MM" na hora local.
    pub mes: String,
    pub mais: u64,
    pub menos: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Contagem {
    pub nome: String,
    pub total: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    /// Commits por semana nas últimas 52 semanas (a última é a atual).
    pub semanas52: Vec<u32>,
    /// Linhas adicionadas e removidas por mês (só os meses com commit).
    pub meses: Vec<Mes>,
    /// [dia da semana 0=segunda..6=domingo][hora 0..23], hora local.
    pub calor: Vec<Vec<u32>>,
    /// Top 10 autores por commits.
    pub autores: Vec<Contagem>,
    /// Top 15 arquivos mais alterados (número de commits que mexeram nele).
    pub arquivos: Vec<Contagem>,
    pub commits: u32,
}

/// Formato do `git log` das estatísticas: data unix, autor e "AAAA-MM|Dia|HH" local.
pub const STATS_FORMAT: &str = "--pretty=format:%x1e%at%x1f%an%x1f%ad";
pub const STATS_DATE: &str = "--date=format-local:%Y-%m|%a|%H";

/// Saída de `git log {STATS_FORMAT} {STATS_DATE} --numstat` do último ano.
pub fn parse_stats(text: &str, now: i64) -> Stats {
    const WEEK: i64 = 7 * 86_400;
    const DIAS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    let mut st = Stats { semanas52: vec![0; 52], calor: vec![vec![0; 24]; 7], ..Default::default() };
    let mut meses: std::collections::BTreeMap<String, (u64, u64)> = Default::default();
    let mut autores: std::collections::HashMap<String, u32> = Default::default();
    let mut arquivos: std::collections::HashMap<String, u32> = Default::default();
    for chunk in text.split('\x1e') {
        let chunk = chunk.trim_start_matches(['\n', '\r']);
        let (head, rest) = chunk.split_once('\n').unwrap_or((chunk, ""));
        let f: Vec<&str> = head.trim_end_matches('\r').splitn(3, '\x1f').collect();
        let Some(at) = f.first().and_then(|t| t.trim().parse::<i64>().ok()) else { continue };
        st.commits += 1;
        let age = now - at;
        if (0..52 * WEEK).contains(&age) {
            st.semanas52[51 - (age / WEEK) as usize] += 1;
        }
        let autor = f.get(1).map(|a| a.trim()).filter(|a| !a.is_empty()).unwrap_or("(sem nome)");
        *autores.entry(autor.to_string()).or_default() += 1;
        let local: Vec<&str> = f.get(2).map(|d| d.split('|').collect()).unwrap_or_default();
        let mes = local.first().map(|m| m.trim().to_string()).unwrap_or_default();
        if let (Some(dia), Some(hora)) = (local.get(1).and_then(|d| DIAS.iter().position(|x| x == &d.trim())), local.get(2).and_then(|h| h.trim().parse::<usize>().ok())) {
            if hora < 24 {
                st.calor[dia][hora] += 1;
            }
        }
        let m = meses.entry(mes).or_default();
        for line in rest.lines() {
            let mut parts = line.splitn(3, '\t');
            let (Some(add), Some(del), Some(path)) = (parts.next(), parts.next(), parts.next()) else { continue };
            // Binários vêm como "-\t-".
            m.0 += add.parse::<u64>().unwrap_or(0);
            m.1 += del.parse::<u64>().unwrap_or(0);
            *arquivos.entry(path.trim().to_string()).or_default() += 1;
        }
    }
    st.meses = meses.into_iter().filter(|(k, _)| !k.is_empty()).map(|(mes, (mais, menos))| Mes { mes, mais, menos }).collect();
    let top = |map: std::collections::HashMap<String, u32>, n: usize| {
        let mut v: Vec<Contagem> = map.into_iter().map(|(nome, total)| Contagem { nome, total }).collect();
        v.sort_by(|a, b| b.total.cmp(&a.total).then(a.nome.cmp(&b.nome)));
        v.truncate(n);
        v
    };
    st.autores = top(autores, 10);
    st.arquivos = top(arquivos, 15);
    st
}

/// Estatísticas dos últimos 12 meses do HEAD.
pub fn stats(exe: &Path, dir: &Path) -> Result<Stats, String> {
    let out = run(
        exe,
        dir,
        &[
            "log", "--since=1.year", "--no-merges", "--no-renames", "--no-ext-diff", "--no-textconv",
            STATS_DATE, STATS_FORMAT, "--numstat", "HEAD", "--",
        ],
    )?;
    Ok(parse_stats(&out, super::now()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/painel").join(name)).unwrap()
    }

    #[test]
    fn parses_log_with_accents_pipes_and_stats() {
        let list = parse_log(&fixture("git-log.txt"));
        assert_eq!(list.len(), 4);
        assert_eq!(list[0].msg, "Corrige cálculo | arredondamento (ação)");
        assert_eq!(list[0].autor, "José Antônio");
        assert_eq!((list[0].arquivos, list[0].mais, list[0].menos), (3, 10, 2));
        assert_eq!(list[0].data, 1764200000);
        // Só inserções; autor vazio; assunto com \x1f não quebra os campos.
        assert_eq!((list[1].arquivos, list[1].mais, list[1].menos), (1, 5, 0));
        assert_eq!(list[1].autor, "");
        assert_eq!((list[2].arquivos, list[2].mais, list[2].menos), (2, 0, 7));
        // Commit sem alterações de arquivo (--allow-empty): sem shortstat.
        assert_eq!((list[3].arquivos, list[3].mais), (0, 0));
        assert_eq!(list[3].curto, "d4e5f6a");
    }

    #[test]
    fn parses_stats() {
        let now = 2_000_000_000;
        let rec = |at: i64, autor: &str, local: &str, numstat: &str| format!("\x1e{at}\x1f{autor}\x1f{local}\n{numstat}");
        let text = [
            rec(now - 3600, "Ana", "2033-05|Wed|14", "10\t2\tsrc/a.php\n3\t0\tREADME.md\n"),
            rec(now - 86_400, "Ana", "2033-05|Tue|09", "1\t1\tsrc/a.php\n-\t-\tlogo.png\n"),
            rec(now - 40 * 86_400, "José Ação", "2033-04|Sun|23", "0\t5\tsrc/b.php\n"),
            rec(now - 400 * 86_400, "", "2032-04|Mon|00", ""),
        ]
        .concat();
        let st = parse_stats(&text, now);
        assert_eq!(st.commits, 4);
        assert_eq!(st.semanas52[51], 2);
        assert_eq!(st.semanas52.iter().sum::<u32>(), 3); // 400 dias fica fora das 52 semanas
        assert_eq!(st.calor[2][14], 1); // quarta 14h
        assert_eq!(st.calor[6][23], 1); // domingo 23h
        assert_eq!(st.meses.iter().find(|m| m.mes == "2033-05").map(|m| (m.mais, m.menos)), Some((14, 3)));
        assert_eq!(st.autores[0], Contagem { nome: "Ana".into(), total: 2 });
        assert!(st.autores.iter().any(|a| a.nome == "(sem nome)"));
        assert_eq!(st.arquivos[0], Contagem { nome: "src/a.php".into(), total: 2 });
    }

    #[test]
    fn parses_status() {
        let st = parse_status(&fixture("git-status.txt"));
        assert_eq!(st.branch.as_deref(), Some("main"));
        assert_eq!(st.upstream.as_deref(), Some("origin/main"));
        assert_eq!((st.ahead, st.behind), (2, 1));
        assert_eq!(st.alteracoes, Alteracoes { m: 2, a: 1, d: 1, u: 2 });
        let empty = parse_status("## No commits yet on master\n?? index.php\n");
        assert_eq!(empty.branch.as_deref(), Some("master"));
        assert_eq!(empty.alteracoes.u, 1);
        assert_eq!(parse_status("## HEAD (no branch)\n").branch, None);
        assert_eq!(parse_status("## dev\n").upstream, None);
    }

    #[test]
    fn parses_status_z() {
        let m = parse_status_z(" M src/a b.php\0?? novo\t\"x\".md\0D  velho.php\0A  add.php\0");
        let v: Vec<(&str, &str)> = m.iter().map(|m| (m.status.as_str(), m.caminho.as_str())).collect();
        assert_eq!(v, vec![("M", "src/a b.php"), ("?", "novo\t\"x\".md"), ("D", "velho.php"), ("A", "add.php")]);
    }

    #[test]
    fn remote_without_credentials() {
        assert_eq!(clean_remote("https://jose:glpat-SEGREDO@gitlab.com/Jose/App.git"), "gitlab.com/jose/app");
        assert_eq!(clean_remote("git@github.com:josejuniorgyn/jjphpmy.git"), "github.com/josejuniorgyn/jjphpmy");
        assert_eq!(clean_remote("ssh://git@gitlab.com:2222/grupo/sub/proj.git/"), "gitlab.com/grupo/sub/proj");
        assert_eq!(clean_remote("https://github.com/a/b"), "github.com/a/b");
        let leak = clean_remote("https://user:p@ss@gitlab.com/g/app.git");
        assert_eq!(leak, "gitlab.com/g/app");
        assert!(!clean_remote("C:\\repos\\x").contains('@'));
    }

    #[test]
    fn parses_name_status() {
        let list = parse_name_status("M\tsrc/a.php\nA\tnovo ção.txt\nD\tvelho.js\nR100\tantigo.php\tnovo.php\n");
        assert_eq!(list.len(), 4);
        assert_eq!(list[1].caminho, "novo ção.txt");
        assert_eq!(list[3].status, "R");
        assert_eq!(list[3].antigo.as_deref(), Some("antigo.php"));
    }

    #[test]
    fn validates_hash_and_branch() {
        assert!(valid_hash("a1b2c3d").is_ok() && valid_hash("A1B2C3D").is_err() && valid_hash("--all").is_err());
        for ok in ["feature/nova-tela", "main", "release@2026", "fix+1", "issue#12"] {
            assert!(valid_branch(ok).is_ok(), "{ok}");
        }
        for bad in ["--output=x", "a..b", "", "a b", "/x", "x.lock", "a@{1}", "a~1", "a:b", "a*", ".x", "a/"] {
            assert!(valid_branch(bad).is_err(), "{bad}");
        }
    }

    /// Repositório de verdade numa pasta temporária: log, status, arquivos e diff.
    /// `cargo test live_painel_git -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_painel_git() {
        let exe = find(&Config::load()).expect("git instalado");
        let dir = std::env::temp_dir().join("jjphpmy-painel-git");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let g = |args: &[&str]| run(&exe, &dir, args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
        g(&["init", "-q", "-b", "main"]);
        g(&["config", "user.name", "José Ação"]);
        g(&["config", "user.email", "teste@example.com"]);
        std::fs::write(dir.join("a.php"), "<?php\necho 1;\n").unwrap();
        g(&["add", "."]);
        g(&["commit", "-q", "-m", "Primeiro | ação"]);
        std::fs::write(dir.join("a.php"), "<?php\necho 2;\necho 3;\n").unwrap();
        g(&["commit", "-q", "-am", "Segundo"]);
        std::fs::write(dir.join("novo.txt"), "x").unwrap();

        let page = commits(&exe, &dir, None, 0, 1, None, None).unwrap();
        println!("{page:?}");
        assert!(page.tem_mais && page.commits[0].msg == "Segundo" && page.commits[0].mais == 2);
        let busca = commits(&exe, &dir, Some("main"), 0, 50, Some("AÇÃO"), Some("José")).unwrap();
        assert_eq!(busca.commits.len(), 1);
        assert_eq!(busca.commits[0].autor, "José Ação");
        let st = parse_status(&g(&["status", "--porcelain=v1", "-b"]));
        assert_eq!((st.branch.as_deref(), st.alteracoes.u), (Some("main"), 1));
        let hash = &page.commits[0].hash;
        assert_eq!(commit_files(&exe, &dir, hash).unwrap()[0].caminho, "a.php");
        assert!(commit_diff(&exe, &dir, hash, "a.php", false).unwrap().texto.contains("+echo 3;"));
        // .env commitado: o diff vem mascarado até "revelar".
        std::fs::write(dir.join(".env"), "DB_PASSWORD=segredo\n").unwrap();
        g(&["add", ".env"]);
        g(&["commit", "-q", "-m", "env"]);
        let h = commits(&exe, &dir, None, 0, 1, None, None).unwrap().commits[0].hash.clone();
        let d = commit_diff(&exe, &dir, &h, ".env", false).unwrap();
        assert!(d.mascarado && !d.texto.contains("segredo") && d.texto.contains("+DB_PASSWORD=••••"));
        assert!(commit_diff(&exe, &dir, &h, ".env", true).unwrap().texto.contains("segredo"));
        // Um fsmonitor malicioso no .git/config não roda.
        g(&["config", "core.fsmonitor", "cmd /c echo x > fsmonitor-rodou.txt"]);
        let _ = run(&exe, &dir, &["status", "--porcelain=v1", "-b"]);
        assert!(!dir.join("fsmonitor-rodou.txt").exists());
        assert_eq!(branches(&exe, &dir), ["main"]);
        let st = stats(&exe, &dir).unwrap();
        println!("{st:?}");
        assert_eq!((st.commits, st.semanas52[51], st.autores[0].nome.as_str()), (3, 3, "José Ação"));
        assert_eq!(st.calor.iter().flatten().sum::<u32>(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
