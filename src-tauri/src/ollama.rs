//! Ollama: modelos de IA locais.
//!
//! O Ollama é só o servidor de modelos (serviço na aba Serviços e Portas). Quem
//! lê e edita os arquivos do projeto é um agente que o JJPHPMY já conhece: o
//! Claude Code (pela API compatível com a Anthropic do Ollama) e o Codex CLI
//! (provedor local `ollama`). Aqui ficam as duas "CLIs" a mais, "Claude Code +
//! Ollama" e "Codex + Ollama", e a lista, o download e a remoção de modelos.
//!
//! Nada vindo da interface entra numa linha de comando além do nome do modelo,
//! que só passa se casar com [`valid_modelo`].

use crate::config::Config;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

/// (id da variante, id da CLI base, nome na tela).
pub const VARIANTES: [(&str, &str, &str); 2] = [("claude-ollama", "claude", "Claude Code + Ollama"), ("codex-ollama", "codex", "Codex + Ollama")];

/// Id da CLI que realmente roda (a variante usa o executável da base).
pub fn base(cli: &str) -> &str {
    VARIANTES.iter().find(|v| v.0 == cli).map(|v| v.1).unwrap_or(cli)
}

pub fn e_variante(cli: &str) -> bool {
    VARIANTES.iter().any(|v| v.0 == cli)
}

pub fn porta(cfg: &Config) -> u16 {
    cfg.service("ollama").map(|s| s.port).filter(|p| *p > 0).unwrap_or(11434)
}

pub fn url(cfg: &Config) -> String {
    format!("http://127.0.0.1:{}", porta(cfg))
}

/// GET simples (HTTP/1.0, sem dependência async) no Ollama local; `None` se
/// não houver resposta 200 em até 2 s.
fn http_get(cfg: &Config, caminho: &str) -> Option<String> {
    use std::io::{Read, Write};
    let mut s = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], porta(cfg))), Duration::from_millis(300)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    s.set_write_timeout(Some(Duration::from_secs(2))).ok()?;
    s.write_all(format!("GET {caminho} HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n").as_bytes()).ok()?;
    let mut resp = Vec::new();
    s.take(8 << 20).read_to_end(&mut resp).ok()?;
    let texto = String::from_utf8_lossy(&resp);
    let (cabecalho, corpo) = texto.split_once("\r\n\r\n")?;
    cabecalho.lines().next().filter(|l| l.contains(" 200 "))?;
    Some(corpo.to_string())
}

/// O serviço na porta é mesmo o Ollama (responde `/api/version`), e não
/// outro programa que ocupou a porta.
pub fn rodando(cfg: &Config) -> bool {
    http_get(cfg, "/api/version").is_some_and(|c| c.contains("\"version\""))
}

/// Pasta da versão ativa do pacote Ollama do JJPHPMY.
pub fn instalado(cfg: &Config) -> Option<PathBuf> {
    cfg.installed
        .iter()
        .find(|p| p.id == "ollama" && p.active && Path::new(&p.path).join("ollama.exe").is_file())
        .map(|p| PathBuf::from(&p.path))
}

/// Nome de modelo do Ollama: `qwen3-coder:30b`, `gpt-oss:20b`, `usuario/modelo:tag`,
/// `hf.co/org/modelo:Q4` e de um registro com porta (`localhost:5000/ns/modelo:tag`).
pub fn valid_modelo(m: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    m.len() <= 160
        && RE
            .get_or_init(|| {
                Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._-]*(:[0-9]{1,5}(/[A-Za-z0-9][A-Za-z0-9._-]*){1,3}|(/[A-Za-z0-9][A-Za-z0-9._-]*){0,3})(:[A-Za-z0-9][A-Za-z0-9._-]*)?$").unwrap()
            })
            .is_match(m)
}

/// O modelo está baixado (o Ollama lista "modelo" como "modelo:latest").
pub fn tem_modelo(nomes: &[String], m: &str) -> bool {
    // A tag fica no último segmento (o ":5000" de um registro não é tag).
    let sem_tag = !m.rsplit('/').next().unwrap_or(m).contains(':');
    nomes.iter().any(|n| n == m || (sem_tag && *n == format!("{m}:latest")))
}

fn modelo(cfg: &Config) -> Result<&str, String> {
    let m = cfg.settings.ollama_modelo.trim();
    if m.is_empty() {
        return Err("Escolha o modelo do Ollama em Configurações → Ollama (modelos locais).".into());
    }
    if !valid_modelo(m) {
        return Err(format!("Nome de modelo do Ollama inválido: {m}"));
    }
    Ok(m)
}

/// Argumentos que escolhem o modelo (vazio se `cli` não for uma variante).
/// Conferidos no `--help`: Claude Code 2.1.332 (`--model`) e Codex CLI 0.172.0
/// (`-m` e `-c`, que também existem no `exec resume`, ao contrário do `--oss`).
pub fn args(cfg: &Config, cli: &str) -> Result<Vec<String>, String> {
    if !e_variante(cli) {
        return Ok(vec![]);
    }
    let m = modelo(cfg)?.to_string();
    Ok(match base(cli) {
        "claude" => vec!["--model".into(), m],
        // Sem aspas no valor: o -c aceita texto puro quando não é TOML, e o
        // abrir.cmd tiraria as aspas de qualquer jeito.
        _ => vec!["-c".into(), "model_provider=ollama".into(), "-m".into(), m],
    })
}

/// Variáveis de ambiente que apontam a CLI para o Ollama do JJPHPMY.
pub fn env(cfg: &Config, cli: &str) -> Result<Vec<(String, String)>, String> {
    if !e_variante(cli) {
        return Ok(vec![]);
    }
    let m = modelo(cfg)?.to_string();
    let par = |k: &str, v: &str| (k.to_string(), v.to_string());
    Ok(match base(cli) {
        // Documentação do Ollama (integrations/claude-code): token "ollama" e a
        // chave vazia. Os modelos "rápido", "padrão" e dos subagentes também vão
        // para o modelo local (os nomes da Anthropic não existem no Ollama).
        "claude" => vec![
            par("ANTHROPIC_BASE_URL", &url(cfg)),
            par("ANTHROPIC_AUTH_TOKEN", "ollama"),
            par("ANTHROPIC_API_KEY", ""),
            par("ANTHROPIC_DEFAULT_OPUS_MODEL", &m),
            par("ANTHROPIC_DEFAULT_SONNET_MODEL", &m),
            par("ANTHROPIC_DEFAULT_HAIKU_MODEL", &m),
            par("CLAUDE_CODE_SUBAGENT_MODEL", &m),
            par("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
        ],
        // Variáveis lidas pelo provedor local do Codex (conferidas no binário 0.172.0).
        _ => vec![par("CODEX_OSS_BASE_URL", &format!("{}/v1", url(cfg))), par("CODEX_OSS_PORT", &porta(cfg).to_string())],
    })
}

/// Erro claro antes de rodar uma variante sem o Ollama no ar.
pub fn conferir(cfg: &Config, cli: &str) -> Result<(), String> {
    if !e_variante(cli) {
        return Ok(());
    }
    let m = modelo(cfg)?;
    if !rodando(cfg) {
        return Err(format!("O Ollama não está rodando na porta {}. Inicie em Serviços e Portas.", porta(cfg)));
    }
    // Modelo removido depois de escolhido: a CLI falharia com um 404 confuso.
    if let Some(nomes) = http_get(cfg, "/api/tags").and_then(|c| parse_tags(&c).ok()).map(|v| v.into_iter().map(|x| x.nome).collect::<Vec<_>>()) {
        if !tem_modelo(&nomes, m) {
            return Err(format!("O modelo {m} não está baixado no Ollama. Baixe em Configurações → Ollama (modelos locais) ou escolha outro."));
        }
    }
    Ok(())
}

/* ---------- Modelos (API REST do Ollama) ---------- */

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Modelo {
    pub nome: String,
    pub tamanho: u64,
    pub modificado: String,
    pub parametros: Option<String>,
    pub quantizacao: Option<String>,
}

#[derive(Deserialize)]
struct Tags {
    #[serde(default)]
    models: Vec<Tag>,
}

#[derive(Deserialize)]
struct Tag {
    name: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    modified_at: String,
    #[serde(default)]
    details: Option<Detalhes>,
}

#[derive(Deserialize)]
struct Detalhes {
    parameter_size: Option<String>,
    quantization_level: Option<String>,
}

pub fn parse_tags(json: &str) -> Result<Vec<Modelo>, String> {
    let t: Tags = serde_json::from_str(json).map_err(|e| format!("Resposta inesperada do Ollama: {e}"))?;
    let mut v: Vec<Modelo> = t
        .models
        .into_iter()
        .map(|m| Modelo {
            nome: m.name,
            tamanho: m.size,
            modificado: m.modified_at,
            parametros: m.details.as_ref().and_then(|d| d.parameter_size.clone()),
            quantizacao: m.details.and_then(|d| d.quantization_level),
        })
        .collect();
    v.sort_by(|a, b| a.nome.cmp(&b.nome));
    Ok(v)
}

fn cliente() -> Result<reqwest::Client, String> {
    // read_timeout: um download parado (rede caiu, Ollama travou) vira erro em
    // 2 min e libera o próximo; enquanto baixa, o Ollama manda progresso o tempo todo.
    reqwest::Client::builder().connect_timeout(Duration::from_secs(5)).read_timeout(Duration::from_secs(120)).build().map_err(|e| e.to_string())
}

fn sem_servico(cfg: &Config) -> String {
    format!("O Ollama não está rodando na porta {}. Inicie em Serviços e Portas.", porta(cfg))
}

pub async fn listar(cfg: &Config) -> Result<Vec<Modelo>, String> {
    if !rodando(cfg) {
        return Err(sem_servico(cfg));
    }
    let r = cliente()?
        .get(format!("{}/api/tags", url(cfg)))
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| format!("Ollama: {e}"))?;
    let texto = r.text().await.map_err(|e| e.to_string())?;
    parse_tags(&texto)
}

/// Progresso do download (uma linha do `/api/pull`).
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Progresso {
    pub status: String,
    pub total: Option<u64>,
    pub baixado: Option<u64>,
    pub erro: Option<String>,
}

pub fn parse_pull(linha: &str) -> Option<Progresso> {
    let d: serde_json::Value = serde_json::from_str(linha.trim()).ok()?;
    let erro = d.get("error").and_then(|v| v.as_str()).map(String::from);
    Some(Progresso {
        status: d.get("status").and_then(|v| v.as_str()).unwrap_or(if erro.is_some() { "erro" } else { "" }).chars().take(200).collect(),
        total: d.get("total").and_then(|v| v.as_u64()),
        baixado: d.get("completed").and_then(|v| v.as_u64()),
        erro,
    })
}

fn cancelar_flag() -> &'static AtomicBool {
    static C: AtomicBool = AtomicBool::new(false);
    &C
}

fn baixando() -> &'static AtomicBool {
    static B: AtomicBool = AtomicBool::new(false);
    &B
}

/// Só marca se houver download: um clique antigo não cancela o próximo.
pub fn cancelar() {
    if baixando().load(Ordering::SeqCst) {
        cancelar_flag().store(true, Ordering::SeqCst);
    }
}

/// Há um download em andamento (a tela recarregada mostra o estado).
pub fn baixando_agora() -> bool {
    baixando().load(Ordering::SeqCst)
}

/// Solta a marca de "baixando" ao sair (com erro ou não).
struct Baixando;
impl Drop for Baixando {
    fn drop(&mut self) {
        baixando().store(false, Ordering::SeqCst);
    }
}

/// Baixa um modelo (um download por vez), mandando o progresso. Cancelar fecha
/// a conexão, e o Ollama interrompe o download (o que já veio fica guardado).
pub async fn baixar(cfg: &Config, nome: &str, mut progresso: impl FnMut(Progresso)) -> Result<(), String> {
    if !valid_modelo(nome) {
        return Err(format!("Nome de modelo inválido: {nome}"));
    }
    if !rodando(cfg) {
        return Err(sem_servico(cfg));
    }
    if baixando().swap(true, Ordering::SeqCst) {
        return Err("Já há um modelo sendo baixado. Espere terminar ou cancele.".into());
    }
    let _marca = Baixando;
    cancelar_flag().store(false, Ordering::SeqCst);
    let mut r = cliente()?
        .post(format!("{}/api/pull", url(cfg)))
        .json(&serde_json::json!({ "model": nome, "stream": true }))
        .send()
        .await
        .map_err(|e| format!("Ollama: {e}"))?;
    if !r.status().is_success() {
        let corpo = r.text().await.unwrap_or_default();
        let msg = parse_pull(&corpo).and_then(|p| p.erro).unwrap_or(corpo);
        return Err(format!("O Ollama recusou o download: {}", msg.chars().take(300).collect::<String>()));
    }
    let mut buf: Vec<u8> = Vec::new();
    let mut ok = false;
    loop {
        if cancelar_flag().load(Ordering::SeqCst) {
            return Err("Download cancelado.".into());
        }
        // O Ollama manda uma linha de progresso várias vezes por segundo, então o
        // cancelamento é conferido logo.
        let Some(parte) = r.chunk().await.map_err(|e| format!("Ollama: {e}"))? else { break };
        buf.extend_from_slice(&parte);
        while let Some(i) = buf.iter().position(|&b| b == b'\n') {
            let linha: Vec<u8> = buf.drain(..=i).collect();
            if let Some(p) = parse_pull(&String::from_utf8_lossy(&linha)) {
                if let Some(e) = &p.erro {
                    return Err(format!("Ollama: {}", e.chars().take(300).collect::<String>()));
                }
                ok |= p.status == "success";
                progresso(p);
            }
        }
        // Linha sem fim gigante: não guarda além de 64 KB.
        if buf.len() > 65_536 {
            buf.clear();
        }
    }
    if ok {
        Ok(())
    } else {
        Err("O download terminou sem confirmação do Ollama.".into())
    }
}

pub async fn remover(cfg: &Config, nome: &str) -> Result<(), String> {
    if !valid_modelo(nome) {
        return Err(format!("Nome de modelo inválido: {nome}"));
    }
    if !rodando(cfg) {
        return Err(sem_servico(cfg));
    }
    let r = cliente()?
        .delete(format!("{}/api/delete", url(cfg)))
        .json(&serde_json::json!({ "model": nome }))
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| format!("Ollama: {e}"))?;
    if r.status().is_success() {
        Ok(())
    } else {
        let corpo = r.text().await.unwrap_or_default();
        Err(format!("O Ollama não removeu o modelo: {}", parse_pull(&corpo).and_then(|p| p.erro).unwrap_or(corpo)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(modelo: &str) -> Config {
        let mut c = Config::default();
        c.settings.ollama_modelo = modelo.into();
        c
    }

    #[test]
    fn nomes_de_modelo() {
        for ok in ["qwen3-coder:30b", "gpt-oss:20b", "llama3.2", "usuario/modelo:q4_K_M", "hf.co/org/modelo:Q4", "localhost:5000/ns/modelo:tag", "llama3:8"] {
            assert!(valid_modelo(ok), "{ok}");
        }
        for ruim in ["", ":30b", "a b", "x&calc", "x\"y", "x;y", "a:b:c", "-m", "x%PATH%", "../x", "a/../b", "a:5000:x/b", "x\n"] {
            assert!(!valid_modelo(ruim), "{ruim}");
        }
        let nomes = vec!["llama3.2:latest".to_string(), "qwen3-coder:30b".to_string(), "localhost:5000/ns/m:latest".to_string()];
        assert!(tem_modelo(&nomes, "llama3.2") && tem_modelo(&nomes, "llama3.2:latest") && tem_modelo(&nomes, "qwen3-coder:30b"));
        assert!(tem_modelo(&nomes, "localhost:5000/ns/m"));
        assert!(!tem_modelo(&nomes, "qwen3-coder") && !tem_modelo(&nomes, "gpt-oss:20b"));
    }

    #[test]
    fn variantes_e_argumentos() {
        assert_eq!(base("claude-ollama"), "claude");
        assert_eq!(base("codex-ollama"), "codex");
        assert_eq!(base("gemini"), "gemini");
        let c = cfg("qwen3-coder:30b");
        assert_eq!(args(&c, "claude").unwrap(), Vec::<String>::new());
        assert_eq!(args(&c, "claude-ollama").unwrap(), ["--model", "qwen3-coder:30b"]);
        assert_eq!(args(&c, "codex-ollama").unwrap(), ["-c", "model_provider=ollama", "-m", "qwen3-coder:30b"]);
        assert!(args(&cfg(""), "claude-ollama").unwrap_err().contains("Escolha o modelo"));
        assert!(args(&cfg("x&y"), "codex-ollama").is_err());
        let e = env(&c, "claude-ollama").unwrap();
        assert!(e.contains(&("ANTHROPIC_BASE_URL".into(), "http://127.0.0.1:11434".into())));
        assert!(e.contains(&("ANTHROPIC_API_KEY".into(), String::new())));
        assert!(e.contains(&("ANTHROPIC_DEFAULT_HAIKU_MODEL".into(), "qwen3-coder:30b".into())));
        let e = env(&c, "codex-ollama").unwrap();
        assert!(e.contains(&("CODEX_OSS_BASE_URL".into(), "http://127.0.0.1:11434/v1".into())));
        assert!(env(&c, "codex").unwrap().is_empty());
    }

    #[test]
    fn respostas_da_api() {
        let tags = r#"{"models":[{"name":"qwen3-coder:30b","model":"qwen3-coder:30b","modified_at":"2026-12-01T10:00:00Z","size":18556700761,"digest":"x","details":{"format":"gguf","family":"qwen3moe","parameter_size":"30.5B","quantization_level":"Q4_K_M"}},{"name":"gpt-oss:20b","size":13780000000}]}"#;
        let m = parse_tags(tags).unwrap();
        assert_eq!(m[0].nome, "gpt-oss:20b");
        assert_eq!(m[1].parametros.as_deref(), Some("30.5B"));
        assert_eq!(m[1].tamanho, 18556700761);
        assert!(parse_tags("{}").unwrap().is_empty());
        let p = parse_pull(r#"{"status":"pulling 3a7b","digest":"sha256:3a7b","total":18000,"completed":900}"#).unwrap();
        assert_eq!((p.total, p.baixado, p.erro), (Some(18000), Some(900), None));
        assert_eq!(parse_pull(r#"{"status":"success"}"#).unwrap().status, "success");
        assert_eq!(parse_pull(r#"{"error":"pull model manifest: file does not exist"}"#).unwrap().erro.as_deref(), Some("pull model manifest: file does not exist"));
        assert!(parse_pull("lixo").is_none());
    }
}
