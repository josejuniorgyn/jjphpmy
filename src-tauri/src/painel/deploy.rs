//! Instala a página web do Painel de Projetos (http://localhost/ e
//! http://localhost/_jjphpmy/) a cada início do app e quando o Document Root muda.
//!
//! - `www\_jjphpmy\`: api.php, páginas e bibliotecas, sempre atualizados (são do JJPHPMY).
//! - `www\index.html`: só é criado se não existir `index.php` nem `index.html`; um
//!   `index.html` criado pelo JJPHPMY (marcado e sem edição) é atualizado; um que
//!   não é nosso, ou foi editado, nunca é tocado. Um `index.php` tem prioridade no
//!   Apache e no Nginx, então o painel fica só em /_jjphpmy/.
//! - `etc\painel\config.json`: caminhos e dados que o api.php lê.

use crate::confgen::{fwd, Layout};
use crate::config::Config;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

const VERSAO: &str = env!("CARGO_PKG_VERSION");
const MARCA: &str = "<!-- jjphpmy-painel";

/// Arquivos da página (caminho dentro de `_jjphpmy`, conteúdo).
fn arquivos() -> Vec<(&'static str, &'static [u8])> {
    vec![
        ("index.html", include_bytes!("../../painel-web/index.html")),
        ("web.js", include_bytes!("../../painel-web/web.js")),
        ("web-inicio.js", include_bytes!("../../painel-web/web-inicio.js")),
        ("painel.js", include_bytes!("../../../src/painel.js")),
        ("app.css", include_bytes!("../../../src/styles.css")),
        ("assets/marked.umd.js", include_bytes!("../../../src/vendor/marked.umd.js")),
        ("assets/purify.min.js", include_bytes!("../../../src/vendor/purify.min.js")),
        ("assets/highlight.min.js", include_bytes!("../../../src/vendor/highlight.min.js")),
        ("assets/highlight-dos.min.js", include_bytes!("../../../src/vendor/highlight-dos.min.js")),
        ("assets/highlight-github.min.css", include_bytes!("../../../src/vendor/highlight-github.min.css")),
        ("assets/highlight-github-dark.min.css", include_bytes!("../../../src/vendor/highlight-github-dark.min.css")),
        ("assets/chart.umd.min.js", include_bytes!("../../../src/vendor/chart.umd.min.js")),
        ("i18n/en.json", include_bytes!("../../../src/i18n/en.json")),
        ("i18n/es.json", include_bytes!("../../../src/i18n/es.json")),
        ("i18n/fr.json", include_bytes!("../../../src/i18n/fr.json")),
        ("i18n/de.json", include_bytes!("../../../src/i18n/de.json")),
        ("i18n/it.json", include_bytes!("../../../src/i18n/it.json")),
        ("i18n/zh-CN.json", include_bytes!("../../../src/i18n/zh-CN.json")),
        ("i18n/ja.json", include_bytes!("../../../src/i18n/ja.json")),
        ("i18n/ru.json", include_bytes!("../../../src/i18n/ru.json")),
    ]
}

const API: &str = include_str!("../../painel-web/api.php");

/// Grava só se o conteúdo mudou (não mexe no mtime à toa).
fn gravar(path: &Path, conteudo: &[u8]) -> Result<bool, String> {
    if fs::read(path).ok().as_deref() == Some(conteudo) {
        return Ok(false);
    }
    if let Some(d) = path.parent() {
        fs::create_dir_all(d).map_err(|e| format!("Não foi possível criar {}: {e}", d.display()))?;
    }
    fs::write(path, conteudo).map_err(|e| format!("Não foi possível gravar {}: {e}", path.display()))?;
    Ok(true)
}

/// Página de entrada com a marca do JJPHPMY na primeira linha (versão + hash do resto).
pub fn pagina_marcada() -> String {
    let corpo = String::from_utf8_lossy(include_bytes!("../../painel-web/index.html")).into_owned();
    let hash = format!("{:x}", Sha256::digest(corpo.as_bytes()));
    format!("{MARCA} v{VERSAO} sha256:{hash} -->\n{corpo}")
}

/// O `index.html` é nosso e não foi editado (a marca confere com o conteúdo)?
pub fn e_nosso(texto: &str) -> bool {
    let Some((primeira, resto)) = texto.split_once('\n') else { return false };
    let Some(hash) = primeira.strip_prefix(MARCA).and_then(|r| r.split("sha256:").nth(1)).map(|h| h.trim_end_matches(['-', '>', ' ', '\r'])) else {
        return false;
    };
    format!("{:x}", Sha256::digest(resto.as_bytes())) == hash
}

#[derive(Debug, PartialEq)]
pub enum Entrada {
    /// http://localhost/ mostra o painel.
    Raiz,
    /// O painel fica só em /_jjphpmy/ (o motivo vai no texto).
    SoJjphpmy(String),
}

/// Aplica as regras do `www\index.html`. `criar = false` (opção desligada) não cria.
pub fn index_raiz(www: &Path, criar: bool) -> Result<Entrada, String> {
    let html = www.join("index.html");
    if www.join("index.php").exists() {
        return Ok(Entrada::SoJjphpmy("existe um index.php em www, que tem prioridade".into()));
    }
    match fs::read_to_string(&html) {
        Ok(t) if e_nosso(&t) => {
            gravar(&html, pagina_marcada().as_bytes())?;
            Ok(Entrada::Raiz)
        }
        Ok(_) => Ok(Entrada::SoJjphpmy("o www\\index.html não é do JJPHPMY (ou foi editado)".into())),
        Err(_) if criar => {
            gravar(&html, pagina_marcada().as_bytes())?;
            Ok(Entrada::Raiz)
        }
        Err(_) => Ok(Entrada::SoJjphpmy("a opção do painel em http://localhost está desligada".into())),
    }
}

/// git.exe real (o `cmd\git.exe` só repassa para ele; o PHP precisa do real para o limite de tempo).
fn git_real(cfg: &Config) -> Option<PathBuf> {
    let cmd = super::git::find(cfg)?;
    let raiz = cmd.parent()?.parent()?;
    let real = raiz.join("mingw64").join("bin").join("git.exe");
    Some(if real.is_file() { real } else { cmd })
}

fn config_json(cfg: &Config, layout: &Layout) -> serde_json::Value {
    let sites: serde_json::Map<String, serde_json::Value> = crate::vhosts::sites(cfg)
        .into_iter()
        .map(|s| (s.folder.clone(), serde_json::json!({ "host": s.host, "url": s.url, "httpsUrl": s.https_url })))
        .collect();
    // Links rápidos para phpMyAdmin/Adminer, só se estiverem instalados.
    let mut ferramentas = serde_json::Map::new();
    let server = if crate::confgen::active_path(cfg, "apache", None).is_some() { "apache" } else { "nginx" };
    let porta = cfg.service(server).map(|s| s.port).unwrap_or(80);
    let base = if porta == 80 { "http://localhost".to_string() } else { format!("http://localhost:{porta}") };
    for (id, nome) in [("phpmyadmin", "phpMyAdmin"), ("adminer", "Adminer")] {
        if cfg.installed.iter().any(|p| p.id == id && p.active) {
            ferramentas.insert(nome.into(), format!("{base}/{id}/").into());
        }
    }
    serde_json::json!({
        "versao": VERSAO,
        "www": fwd(&cfg.settings.document_root),
        "git": git_real(cfg).map(fwd).unwrap_or_default(),
        "cache": fwd(super::cache_dir(layout)),
        "etc": fwd(layout.dir(&["etc", "painel"])),
        "hostnamePattern": cfg.settings.hostname_pattern,
        "idioma": cfg.settings.language,
        "sites": sites,
        "sitePhp": cfg.site_php,
        "ferramentas": ferramentas,
        "sensiveis": super::files::SENSIVEIS,
        "ocultos": super::files::OCULTOS,
    })
}

/// Instala ou atualiza a página. Devolve onde o painel ficou.
pub fn deploy(cfg: &Config, layout: &Layout) -> Result<Entrada, String> {
    let www = PathBuf::from(&cfg.settings.document_root);
    if !www.is_dir() {
        return Err(format!("A pasta {} não existe.", www.display()));
    }
    let conf = layout.dir(&["etc", "painel", "config.json"]);
    let json = serde_json::to_vec_pretty(&config_json(cfg, layout)).map_err(|e| e.to_string())?;
    gravar(&conf, &json)?;
    let dir = www.join("_jjphpmy");
    for (nome, conteudo) in arquivos() {
        let conteudo: Vec<u8> = if nome == "index.html" { pagina_marcada().into_bytes() } else { conteudo.to_vec() };
        gravar(&dir.join(nome), &conteudo)?;
    }
    gravar(&dir.join("api.php"), API.replace("{{config}}", &fwd(&conf)).as_bytes())?;
    index_raiz(&www, cfg.settings.painel_web)
}

/// Aviso do painel só uma vez por versão (e por motivo).
pub fn avisar_uma_vez(layout: &Layout, motivo: &str) -> bool {
    let marca = layout.dir(&["etc", "painel", "aviso.txt"]);
    let chave = format!("{VERSAO}|{motivo}");
    if fs::read_to_string(&marca).ok().as_deref() == Some(chave.as_str()) {
        return false;
    }
    let _ = gravar(&marca, chave.as_bytes());
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(nome: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("jjphpmy-deploy-{nome}"));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn four_rules_for_root_index() {
        // 1. Sem index.php nem index.html: cria.
        let www = temp("r1");
        assert_eq!(index_raiz(&www, true).unwrap(), Entrada::Raiz);
        assert!(e_nosso(&fs::read_to_string(www.join("index.html")).unwrap()));
        // Opção desligada: não cria.
        let www2 = temp("r1b");
        assert!(matches!(index_raiz(&www2, false).unwrap(), Entrada::SoJjphpmy(_)));
        assert!(!www2.join("index.html").exists());

        // 2. Nosso e sem edição: atualiza (versão antiga vira a atual).
        let antigo = pagina_marcada().replacen(&format!("v{VERSAO}"), "v0.0.1", 1);
        fs::write(www.join("index.html"), &antigo).unwrap();
        assert!(e_nosso(&antigo));
        assert_eq!(index_raiz(&www, true).unwrap(), Entrada::Raiz);
        assert_eq!(fs::read_to_string(www.join("index.html")).unwrap(), pagina_marcada());

        // 3. Editado (ou de outra origem): não toca.
        let editado = format!("{}<p>meu</p>", pagina_marcada());
        fs::write(www.join("index.html"), &editado).unwrap();
        assert!(matches!(index_raiz(&www, true).unwrap(), Entrada::SoJjphpmy(_)));
        assert_eq!(fs::read_to_string(www.join("index.html")).unwrap(), editado);
        fs::write(www.join("index.html"), "<h1>do usuário</h1>").unwrap();
        assert!(matches!(index_raiz(&www, true).unwrap(), Entrada::SoJjphpmy(_)));

        // 4. Com index.php: nunca mexe nele nem cria o index.html.
        let www4 = temp("r4");
        fs::write(www4.join("index.php"), "<?php echo 1;").unwrap();
        assert!(matches!(index_raiz(&www4, true).unwrap(), Entrada::SoJjphpmy(_)));
        assert!(!www4.join("index.html").exists());
        assert_eq!(fs::read_to_string(www4.join("index.php")).unwrap(), "<?php echo 1;");
        for d in [www, www2, www4] {
            let _ = fs::remove_dir_all(d);
        }
    }

    #[test]
    fn deploys_files_and_config() {
        let base = temp("tudo");
        let layout = Layout { base: base.clone() };
        let www = base.join("www");
        fs::create_dir_all(www.join("loja")).unwrap();
        let mut cfg = Config::default();
        cfg.settings.document_root = www.display().to_string();
        assert_eq!(deploy(&cfg, &layout).unwrap(), Entrada::Raiz);
        let api = fs::read_to_string(www.join("_jjphpmy").join("api.php")).unwrap();
        assert!(!api.contains("{{config}}") && api.contains("etc/painel/config.json"));
        assert!(www.join("_jjphpmy").join("assets").join("chart.umd.min.js").is_file());
        let conf: serde_json::Value = serde_json::from_slice(&fs::read(base.join("etc").join("painel").join("config.json")).unwrap()).unwrap();
        assert_eq!(conf["www"], fwd(&www));
        assert!(conf["sites"]["loja"]["host"].as_str().unwrap().starts_with("loja."));
        // _jjphpmy não vira site nem projeto.
        assert!(conf["sites"].get("_jjphpmy").is_none());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn warns_once_per_version() {
        let base = temp("aviso");
        let layout = Layout { base: base.clone() };
        assert!(avisar_uma_vez(&layout, "x"));
        assert!(!avisar_uma_vez(&layout, "x"));
        assert!(avisar_uma_vez(&layout, "y"));
        let _ = fs::remove_dir_all(&base);
    }
}
