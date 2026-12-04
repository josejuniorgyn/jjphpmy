//! Integração com IA, nível 1: abrir a CLI de IA que o usuário já instalou e
//! autenticou (Claude Code, Codex, Gemini CLI, Aider ou uma personalizada) no
//! terminal, já na pasta do projeto.
//!
//! O JJPHPMY nunca instala, autentica nem guarda chaves de IA. Nenhum texto
//! livre vindo da interface entra numa linha de comando: a interface manda só
//! o nome do projeto e o id da CLI. O comando vai num arquivo de início gerado
//! aqui (`data\painel\ia\abrir.cmd`), e a pasta do projeto é o diretório de trabalho.

use crate::confgen::Layout;
use crate::config::{CliPersonalizada, Config};
use crate::installer::hidden;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// CLI de terminal ou editor com IA.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Modo {
    /// Roda no terminal, na pasta do projeto.
    Terminal,
    /// Editor (como o VS Code): abre a pasta do projeto nele.
    Editor,
}

/// Uma ferramenta conhecida. As opções de "continuar" foram conferidas no
/// `--help` da versão instalada; sem isso ficam vazias (nunca simular).
pub struct Catalogo {
    pub id: &'static str,
    pub nome: &'static str,
    pub modo: Modo,
    /// Nomes do executável (sem extensão).
    pub exes: &'static [&'static str],
    /// Pastas de instalação conhecidas, dentro de %LOCALAPPDATA%.
    pub pastas: &'static [&'static str],
    /// Argumentos de "Continuar última conversa" (vazio = não tem).
    pub continuar: &'static [&'static str],
    pub instalar: &'static str,
    pub docs: &'static str,
}

pub const CATALOGO: [Catalogo; 13] = [
    Catalogo {
        id: "claude",
        nome: "Claude Code",
        modo: Modo::Terminal,
        exes: &["claude"],
        pastas: &[],
        // Conferido no `claude --help` (2.1.330): -c, --continue.
        continuar: &["--continue"],
        instalar: "npm install -g @anthropic-ai/claude-code",
        docs: "https://docs.claude.com/en/docs/claude-code/overview",
    },
    Catalogo {
        id: "codex",
        nome: "Codex CLI",
        modo: Modo::Terminal,
        exes: &["codex"],
        // O app Codex da OpenAI instala a CLI aqui.
        pastas: &[r"Programs\OpenAI\Codex\bin"],
        // Conferido no `codex resume --help` (0.172.0): --last = a mais recente.
        continuar: &["resume", "--last"],
        instalar: "npm install -g @openai/codex",
        docs: "https://github.com/openai/codex",
    },
    Catalogo {
        id: "copilot",
        nome: "GitHub Copilot CLI",
        modo: Modo::Terminal,
        exes: &["copilot"],
        pastas: &[],
        // Conferido no `copilot --help` (1.0.114): --continue = a sessão mais recente.
        continuar: &["--continue"],
        instalar: "npm install -g @github/copilot",
        docs: "https://docs.github.com/copilot/how-tos/use-copilot-agents/use-copilot-cli",
    },
    Catalogo {
        id: "gemini",
        nome: "Gemini CLI",
        modo: Modo::Terminal,
        exes: &["gemini"],
        pastas: &[],
        // Conferido no `gemini --help` (0.71.1): -r, --resume "latest" = a sessão mais recente.
        continuar: &["--resume", "latest"],
        instalar: "npm install -g @google/gemini-cli",
        docs: "https://github.com/google-gemini/gemini-cli",
    },
    Catalogo {
        id: "aider",
        nome: "Aider",
        modo: Modo::Terminal,
        exes: &["aider"],
        pastas: &[],
        continuar: &[],
        instalar: "python -m pip install aider-install && aider-install",
        docs: "https://aider.chat/docs/install.html",
    },
    Catalogo {
        id: "kilo",
        nome: "Kilo CLI",
        modo: Modo::Terminal,
        exes: &["kilo"],
        pastas: &[],
        // Conferido no `kilo --help` (7.8.40): -c, --continue = a última sessão.
        continuar: &["--continue"],
        instalar: "npm install -g @kilocode/cli",
        docs: "https://kilo.ai/docs/cli",
    },
    Catalogo {
        id: "opencode",
        nome: "OpenCode",
        modo: Modo::Terminal,
        exes: &["opencode"],
        pastas: &[],
        // Conferido no `opencode --help` (1.19.6): -c, --continue = a última sessão.
        continuar: &["--continue"],
        instalar: "npm install -g opencode-ai",
        docs: "https://opencode.ai/docs",
    },
    Catalogo {
        id: "kimi",
        nome: "Kimi Code CLI",
        modo: Modo::Terminal,
        exes: &["kimi"],
        pastas: &[],
        // Conferido no `kimi --help` (2.8.1): -c, --continue = a sessão anterior desta pasta.
        continuar: &["--continue"],
        instalar: "npm install -g @moonshot-ai/kimi-code",
        docs: "https://github.com/MoonshotAI/kimi-code",
    },
    Catalogo {
        id: "kiro",
        nome: "Kiro CLI",
        modo: Modo::Terminal,
        exes: &["kiro-cli"],
        pastas: &[],
        // Documentação oficial (kiro.dev/docs/cli/chat): `kiro-cli chat --resume`
        // retoma a conversa da pasta atual. Não instalado aqui para conferir o --help.
        continuar: &["chat", "--resume"],
        instalar: "instalador do site oficial (kiro.dev)",
        docs: "https://kiro.dev/docs/getting-started/installation/",
    },
    Catalogo {
        id: "cursor-cli",
        nome: "Cursor CLI",
        modo: Modo::Terminal,
        exes: &["cursor-agent", "agent"],
        pastas: &[],
        // Documentação oficial (cursor.com/docs/cli/overview): `agent --continue`
        // continua a sessão anterior. Não instalado aqui para conferir o --help.
        continuar: &["--continue"],
        instalar: "irm 'https://cursor.com/install?win32=true' | iex",
        docs: "https://cursor.com/docs/cli/installation",
    },
    Catalogo {
        id: "antigravity",
        nome: "Antigravity",
        modo: Modo::Editor,
        exes: &["Antigravity", "antigravity"],
        pastas: &[r"Programs\antigravity", r"Programs\Antigravity"],
        continuar: &[],
        instalar: "",
        docs: "https://antigravity.google",
    },
    Catalogo {
        id: "cursor",
        nome: "Cursor",
        modo: Modo::Editor,
        exes: &["Cursor", "cursor"],
        pastas: &[r"Programs\cursor"],
        continuar: &[],
        instalar: "",
        docs: "https://cursor.com/downloads",
    },
    Catalogo {
        id: "windsurf",
        nome: "Windsurf",
        modo: Modo::Editor,
        exes: &["Windsurf", "windsurf"],
        pastas: &[r"Programs\Windsurf"],
        continuar: &[],
        instalar: "",
        docs: "https://windsurf.com/download",
    },
];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CliInfo {
    pub id: String,
    pub nome: String,
    pub instalada: bool,
    pub caminho: Option<String>,
    pub versao: Option<String>,
    /// "exe", "cmd" (shim do npm) ou "ps1".
    pub tipo: Option<String>,
    /// "terminal" (CLI) ou "editor" (abre a pasta no editor).
    pub modo: String,
    /// Tem a opção "Continuar última conversa".
    pub continuar: bool,
    pub instalar: String,
    pub docs: String,
    pub personalizada: bool,
    /// Modos da aba IA (nível 2): "planejar", "editar", "comandos". Vazio = só o terminal.
    pub modos: Vec<String>,
    /// Pacote da aba Pacotes que falta para usar (variantes com Ollama: "ollama").
    pub pacote: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Deteccao {
    pub detectado_em: i64,
    pub clis: Vec<CliInfo>,
}

fn ia_dir(layout: &Layout) -> PathBuf {
    layout.dir(&["data", "painel", "ia"])
}

fn cache_file(layout: &Layout) -> PathBuf {
    ia_dir(layout).join("clis.json")
}

/// Pastas onde procurar: o PATH do JJPHPMY (com PHP, Node, Git), o PATH do
/// processo, o npm global e as pastas de instalação conhecidas.
fn pastas(cfg: &Config, layout: &Layout) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for (k, v) in crate::services::child_env(cfg, layout) {
        if k == "PATH" {
            out.extend(std::env::split_paths(&v));
        }
    }
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    out.extend(env("APPDATA").map(|d| d.join("npm")));
    out.extend(env("USERPROFILE").map(|d| d.join(".local").join("bin")));
    out.extend(env("LOCALAPPDATA").map(|d| d.join("Programs")));
    let mut vistos = std::collections::HashSet::new();
    out.retain(|p| vistos.insert(p.to_string_lossy().to_lowercase()) && p.is_dir());
    out
}

/// O Claude Code que vem dentro do app Claude para desktop
/// (`%LOCALAPPDATA%\Claude-Data\*\claude-code\{versão}\*\claude.exe`), a versão mais nova.
fn claude_do_app() -> Option<PathBuf> {
    let base = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Claude-Data");
    let mut achados: Vec<(Vec<u64>, PathBuf)> = Vec::new();
    for inst in fs::read_dir(base).ok()?.flatten() {
        for ver in fs::read_dir(inst.path().join("claude-code")).into_iter().flatten().flatten() {
            for h in fs::read_dir(ver.path()).into_iter().flatten().flatten() {
                let exe = h.path().join("claude.exe");
                if exe.is_file() {
                    let v = crate::versions::version_key(&ver.file_name().to_string_lossy());
                    achados.push((v, exe));
                }
            }
        }
    }
    achados.sort();
    achados.pop().map(|(_, p)| p)
}

/// Primeiro executável `nome` (.exe, .cmd, .bat ou .ps1) nas pastas.
fn procurar(pastas: &[PathBuf], nome: &str) -> Option<PathBuf> {
    pastas.iter().find_map(|d| ["exe", "cmd", "bat", "ps1"].iter().map(|e| d.join(format!("{nome}.{e}"))).find(|p| p.is_file()))
}

fn tipo_de(p: &Path) -> &'static str {
    match p.extension().map(|e| e.to_string_lossy().to_lowercase()).as_deref() {
        Some("cmd") | Some("bat") => "cmd",
        Some("ps1") => "ps1",
        _ => "exe",
    }
}

/// `--version` com limite de 5 s, sem janela. Só caminhos achados no disco e
/// o argumento fixo `--version` (nada vindo da interface).
pub fn versao(p: &Path) -> Option<String> {
    let mut cmd = match tipo_de(p) {
        "cmd" => {
            let mut c = Command::new("cmd.exe");
            c.args(["/D", "/C"]).arg(p).arg("--version");
            c
        }
        "ps1" => {
            let mut c = Command::new("powershell.exe");
            c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]).arg(p).arg("--version");
            c
        }
        _ => {
            let mut c = Command::new(p);
            c.arg("--version");
            c
        }
    };
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = hidden(&mut cmd).spawn().ok()?;
    let job = crate::services::Job::new().ok()?;
    job.assign(&child);
    let fim = Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() > fim => {
                job.terminate();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => return None,
        }
    }
    let out = child.wait_with_output().ok()?;
    let txt = String::from_utf8_lossy(&out.stdout);
    txt.lines().map(str::trim).find(|l| !l.is_empty()).map(|l| l.chars().take(80).collect())
}

/// Procura as CLIs do catálogo e as personalizadas e grava o cache.
pub fn detectar(cfg: &Config, layout: &Layout) -> Deteccao {
    let dirs = pastas(cfg, layout);
    let mut clis = Vec::new();
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    for c in &CATALOGO {
        // Pastas de instalação conhecidas primeiro (o app instala lá, fora do PATH).
        let extras: Vec<PathBuf> = c.pastas.iter().filter_map(|p| local.as_ref().map(|l| l.join(p))).filter(|p| p.is_dir()).collect();
        let mut achado = c.exes.iter().find_map(|e| procurar(&extras, e).or_else(|| procurar(&dirs, e)));
        if achado.is_none() && c.id == "claude" {
            achado = claude_do_app();
        }
        // Editor: a versão vem do arquivo `version` ao lado (rodar o editor abriria uma janela).
        let versao_de = |p: &Path| match c.modo {
            Modo::Terminal => versao(p),
            Modo::Editor => fs::read_to_string(p.with_file_name("version")).ok().map(|v| v.trim().chars().take(40).collect()),
        };
        clis.push(CliInfo {
            id: c.id.into(),
            nome: c.nome.into(),
            instalada: achado.is_some(),
            versao: achado.as_deref().and_then(versao_de),
            tipo: achado.as_deref().map(|p| tipo_de(p).to_string()),
            modo: if c.modo == Modo::Editor { "editor" } else { "terminal" }.into(),
            caminho: achado.map(|p| p.display().to_string()),
            continuar: !c.continuar.is_empty(),
            instalar: c.instalar.into(),
            docs: c.docs.into(),
            personalizada: false,
            modos: Vec::new(),
            pacote: None,
        });
    }
    for p in &cfg.ia_personalizadas {
        let exe = PathBuf::from(&p.exe);
        let caminho = if exe.is_absolute() { exe.is_file().then_some(exe) } else { procurar(&dirs, p.exe.trim_end_matches(".exe")) };
        clis.push(CliInfo {
            id: p.id.clone(),
            nome: p.nome.clone(),
            instalada: caminho.is_some(),
            versao: None,
            tipo: caminho.as_deref().map(|c| tipo_de(c).to_string()),
            caminho: caminho.map(|c| c.display().to_string()),
            modo: "terminal".into(),
            personalizada: true,
            ..Default::default()
        });
    }
    let d = Deteccao { detectado_em: super::now(), clis };
    if let Ok(json) = serde_json::to_vec_pretty(&d) {
        let _ = super::write_atomic(&cache_file(layout), &json);
    }
    d
}

/// Cache da detecção (ou detecta agora, se não houver).
pub fn clis(cfg: &Config, layout: &Layout, forcar: bool) -> Deteccao {
    let mut d = clis_cache(cfg, layout, forcar);
    // "Claude Code + Ollama" e "Codex + Ollama": o executável da CLI base com um
    // modelo local. Aparecem quando a base está instalada; ficam "não
    // instaladas" até o Ollama existir (pacote do JJPHPMY ou um já rodando na porta).
    let ollama_ok = crate::ollama::instalado(cfg).is_some() || crate::ollama::rodando(cfg);
    let variantes: Vec<CliInfo> = crate::ollama::VARIANTES
        .iter()
        .filter_map(|(id, base, nome)| {
            let b = d.clis.iter().find(|c| c.id == *base && c.instalada)?;
            Some(CliInfo {
                id: (*id).into(),
                nome: (*nome).into(),
                instalada: ollama_ok,
                caminho: b.caminho.clone(),
                versao: b.versao.clone(),
                tipo: b.tipo.clone(),
                modo: "terminal".into(),
                instalar: "Ollama pela aba Pacotes".into(),
                docs: "https://docs.ollama.com".into(),
                pacote: Some("ollama".into()),
                ..Default::default()
            })
        })
        .collect();
    d.clis.extend(variantes);
    // "Continuar" e os modos vêm sempre do catálogo atual (o cache pode ser de outra versão).
    for c in &mut d.clis {
        if let Some(cat) = CATALOGO.iter().find(|x| x.id == crate::ollama::base(&c.id)) {
            c.continuar = !cat.continuar.is_empty();
        }
        c.modos = super::ia_run::modos(cfg, &c.id).iter().map(|m| m.id().to_string()).collect();
    }
    d
}

fn clis_cache(cfg: &Config, layout: &Layout, forcar: bool) -> Deteccao {
    if !forcar {
        let cache: Option<Deteccao> = fs::read(cache_file(layout)).ok().and_then(|b| serde_json::from_slice(&b).ok());
        // O cache não vale se as personalizadas ou o catálogo mudaram.
        if let Some(d) = cache.filter(|d| {
            let ids: Vec<&str> = d.clis.iter().filter(|c| c.personalizada).map(|c| c.id.as_str()).collect();
            let cat: Vec<&str> = d.clis.iter().filter(|c| !c.personalizada).map(|c| c.id.as_str()).collect();
            ids == cfg.ia_personalizadas.iter().map(|p| p.id.as_str()).collect::<Vec<_>>()
                && cat == CATALOGO.iter().map(|c| c.id).collect::<Vec<_>>()
        }) {
            return d;
        }
    }
    detectar(cfg, layout)
}

/// Confere uma CLI personalizada digitada em Configurações.
pub fn valida_personalizada(p: &CliPersonalizada) -> Result<(), String> {
    let id_ok = !p.id.is_empty() && p.id.len() <= 40 && p.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !id_ok || CATALOGO.iter().any(|c| c.id == p.id) || crate::ollama::e_variante(&p.id) || p.id == "terminal" {
        return Err(format!("Identificador inválido: {}", p.id));
    }
    if p.nome.trim().is_empty() || p.nome.len() > 60 {
        return Err("Dê um nome de até 60 caracteres para a CLI.".into());
    }
    if p.exe.trim().is_empty() || p.exe.contains(['"', '\n', '\r', '%', '!']) {
        return Err("Executável inválido.".into());
    }
    if p.args.iter().chain(p.args_auto.iter().flatten()).any(|a| a.contains(['\n', '\r', '%', '!'])) {
        return Err("Os argumentos não podem ter %, ! nem quebra de linha.".into());
    }
    Ok(())
}

/// Argumento para um .cmd: entre aspas se tiver espaço ou caractere do cmd.
fn arg_cmd(a: &str) -> String {
    if a.is_empty() || a.contains([' ', '&', '|', '<', '>', '^', '(', ')', ',', ';', '=']) {
        format!("\"{}\"", a.replace('"', ""))
    } else {
        a.to_string()
    }
}

/// Conteúdo do `abrir.cmd`: PATH/PHPRC do JJPHPMY e a CLI. A pasta do projeto
/// não entra no arquivo (é o diretório de trabalho do terminal).
/// `nova`: argumentos para abrir uma conversa nova se a de `args` (continuar)
/// sair com erro, como quando não há conversa anterior na pasta.
pub fn script_cmd(env: &[(String, String)], exe: Option<&Path>, args: &[String], nova: Option<&[String]>) -> Result<String, String> {
    let mut s = String::from("@echo off\r\nrem Gerado pelo JJPHPMY (Abrir com IA). Regravado a cada uso.\r\n");
    for (k, v) in env {
        // % vira %% para o cmd não expandir; aspas no set protegem & e |.
        s.push_str(&format!("set \"{k}={}\"\r\n", v.replace('%', "%%").replace('"', "")));
    }
    if let Some(exe) = exe {
        let e = exe.to_string_lossy();
        if e.contains(['"', '%', '!', '\n', '\r']) {
            return Err(format!("Caminho da CLI inválido: {e}"));
        }
        let linha = |a: &[String]| format!("call \"{e}\" {}", a.iter().map(|x| arg_cmd(x)).collect::<Vec<_>>().join(" ")).trim_end().to_string();
        s.push_str(&linha(args));
        s.push_str("\r\n");
        if let Some(nova) = nova {
            s.push_str("if errorlevel 1 (\r\n  echo.\r\n  echo Nao foi possivel continuar a ultima conversa: abrindo uma nova.\r\n  ");
            s.push_str(&linha(nova));
            s.push_str("\r\n)\r\n");
        }
    }
    Ok(s)
}

/// Abre o terminal na pasta do projeto rodando a CLI (`cli_id = "terminal"`:
/// só o terminal). Windows Terminal se existir; senão, uma janela do cmd.
pub fn abrir_terminal(cfg: &Config, layout: &Layout, pasta: &str, cli_id: &str, continuar: bool) -> Result<String, String> {
    let dir = super::resolver(Path::new(&cfg.settings.document_root), pasta, "")?;
    let dir = super::caminho_normal(&dir);
    let (exe, (args, nova), nome): (Option<PathBuf>, (Vec<String>, Option<Vec<String>>), String) = if cli_id == "terminal" {
        (None, (vec![], None), "Terminal".into())
    } else {
        let d = clis(cfg, layout, false);
        let cli = d.clis.iter().find(|c| c.id == cli_id).ok_or_else(|| format!("CLI desconhecida: {cli_id}"))?;
        let caminho = cli.caminho.clone().filter(|_| cli.instalada).ok_or_else(|| {
            format!("{} não encontrado. Instale ({}) e clique em \"Detectar novamente\" em Configurações.", cli.nome, cli.instalar)
        })?;
        // Variante com Ollama: o modelo vai nos argumentos (e o endereço no ambiente, abaixo).
        crate::ollama::conferir(cfg, cli_id)?;
        let mut args: Vec<String> = crate::ollama::args(cfg, cli_id)?;
        if let Some(p) = cfg.ia_personalizadas.iter().find(|p| p.id == cli_id) {
            args.extend(p.args.iter().cloned());
        }
        // Editor (Antigravity, Cursor...): abre a pasta nele, sem terminal. O
        // caminho vai como argumento do programa (sem shell).
        if cli.modo == "editor" {
            Command::new(&caminho)
                .arg(&dir)
                .spawn()
                .map_err(|e| format!("Não foi possível abrir o {}: {e}", cli.nome))?;
            return Ok(format!("Abrindo {pasta} no {}...", cli.nome));
        }
        // Continua a última conversa da pasta quando a CLI tem essa opção;
        // se não houver conversa anterior, o abrir.cmd abre uma nova.
        let mut nova = None;
        if continuar {
            if let Some(c) = CATALOGO.iter().find(|c| c.id == crate::ollama::base(cli_id) && !c.continuar.is_empty()) {
                nova = Some(args.clone());
                args.extend(c.continuar.iter().map(|a| a.to_string()));
            }
        }
        (Some(PathBuf::from(caminho)), (args, nova), cli.nome.clone())
    };
    let mut env = crate::services::child_env(cfg, layout);
    if cli_id != "terminal" {
        env.extend(crate::ollama::env(cfg, cli_id)?);
    }
    // O Kimi Code usa o Git Bash; o Git portátil do JJPHPMY não fica no lugar padrão.
    if cli_id == "kimi" && std::env::var_os("KIMI_SHELL_PATH").is_none() {
        if let Some(bash) = crate::confgen::active_path(cfg, "git", None).map(|g| g.join("bin").join("bash.exe")).filter(|b| b.exists()) {
            env.push(("KIMI_SHELL_PATH".into(), bash.to_string_lossy().into_owned()));
        }
    }
    let script = script_cmd(&env, exe.as_deref(), &args, nova.as_deref())?;
    let arquivo = ia_dir(layout).join("abrir.cmd");
    fs::create_dir_all(ia_dir(layout)).map_err(|e| e.to_string())?;
    fs::write(&arquivo, script).map_err(|e| format!("Não foi possível gravar {}: {e}", arquivo.display()))?;

    // Windows Terminal: o ";" separa comandos nele, então pasta com ";" usa o cmd.
    let wt = std::env::var_os("LOCALAPPDATA")
        .map(|d| PathBuf::from(d).join(r"Microsoft\WindowsApps\wt.exe"))
        .filter(|p| p.exists());
    if let Some(wt) = wt.filter(|_| !dir.to_string_lossy().contains(';')) {
        Command::new(wt)
            .arg("-d")
            .arg(&dir)
            .args(["cmd.exe", "/k"])
            .arg(&arquivo)
            .spawn()
            .map_err(|e| format!("Não foi possível abrir o Windows Terminal: {e}"))?;
    } else {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NEW_CONSOLE: u32 = 0x10;
            Command::new("cmd.exe")
                .arg("/k")
                .arg(&arquivo)
                .current_dir(&dir)
                .creation_flags(CREATE_NEW_CONSOLE)
                .spawn()
                .map_err(|e| format!("Não foi possível abrir o terminal: {e}"))?;
        }
    }
    Ok(format!("Abrindo {nome} em {pasta}..."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_fake_clis_and_versions() {
        let dir = std::env::temp_dir().join("jjphpmy-ia-detect");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        // Shim no formato do npm (um .cmd) que imprime a versão.
        fs::write(dir.join("gemini.cmd"), "@echo off\r\necho 0.9.1\r\n").unwrap();
        assert_eq!(procurar(&[dir.clone()], "gemini").unwrap().file_name().unwrap(), "gemini.cmd");
        assert!(procurar(&[dir.clone()], "codex").is_none());
        let p = dir.join("gemini.cmd");
        assert_eq!(tipo_de(&p), "cmd");
        assert_eq!(versao(&p).as_deref(), Some("0.9.1"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn launcher_script_never_carries_the_folder_and_escapes_percent() {
        let env = vec![("PATH".to_string(), r"C:\a b;C:\100%\bin".to_string())];
        let s = script_cmd(&env, Some(Path::new(r"C:\Users\x\AppData\Roaming\npm\claude.cmd")), &["--continue".into(), "a b".into(), "x&calc".into()], None).unwrap();
        assert!(s.contains(r#"set "PATH=C:\a b;C:\100%%\bin""#));
        assert!(s.contains(r#"call "C:\Users\x\AppData\Roaming\npm\claude.cmd" --continue "a b" "x&calc""#));
        assert!(!s.contains("errorlevel"));
        assert!(script_cmd(&env, Some(Path::new(r"C:\x%PATH%\a.exe")), &[], None).is_err());
        assert!(!script_cmd(&env, None, &[], None).unwrap().contains("call"));
        // Continuar, com volta para uma conversa nova se não houver anterior.
        let s = script_cmd(&env, Some(Path::new(r"C:\b\codex.cmd")), &["resume".into(), "--last".into()], Some(&[])).unwrap();
        assert!(s.contains("call \"C:\\b\\codex.cmd\" resume --last\r\nif errorlevel 1 (\r\n"));
        assert!(s.contains("  call \"C:\\b\\codex.cmd\"\r\n)\r\n"));
    }

    #[test]
    fn validates_custom_cli() {
        let ok = CliPersonalizada { id: "minha-ia".into(), nome: "Minha IA".into(), exe: "minhaia".into(), args: vec!["--modo".into()], args_auto: None };
        assert!(valida_personalizada(&ok).is_ok());
        for bad in [
            CliPersonalizada { id: "claude".into(), ..ok.clone() },
            CliPersonalizada { id: "a b".into(), ..ok.clone() },
            CliPersonalizada { exe: "a\"&calc".into(), ..ok.clone() },
            CliPersonalizada { args: vec!["%PATH%".into()], ..ok.clone() },
            CliPersonalizada { args_auto: Some(vec!["!x!".into()]), ..ok.clone() },
            CliPersonalizada { nome: " ".into(), ..ok.clone() },
        ] {
            assert!(valida_personalizada(&bad).is_err(), "{bad:?}");
        }
    }

    /// Procura as CLIs reais deste PC (só leitura).
    /// `cargo test live_ia_detect -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_ia_detect() {
        let cfg = Config::load();
        let layout = Layout { base: std::env::temp_dir().join("jjphpmy-ia-live") };
        for c in detectar(&cfg, &layout).clis {
            println!("{}: {} {:?} {:?}", c.nome, c.instalada, c.versao, c.caminho);
        }
        let _ = fs::remove_dir_all(&layout.base);
    }
}
