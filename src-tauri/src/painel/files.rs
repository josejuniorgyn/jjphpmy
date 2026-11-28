//! Árvore de arquivos (uma pasta por vez) e visualizador somente leitura, com
//! limite de 1 MB e valores mascarados em arquivos sensíveis (.env, chaves).

use super::git;
use regex::Regex;
use serde::Serialize;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::OnceLock;

/// Pastas ocultas por padrão na árvore (a interface tem "mostrar ocultos").
pub const OCULTOS: [&str; 7] = [".git", "vendor", "node_modules", "storage/framework", ".idea", "dist", "build"];
/// Arquivos com segredos: o conteúdo vem mascarado até pedir "Mostrar valores".
pub const SENSIVEIS: [&str; 11] = [
    ".env*", "*.pem", "*.key", "*.pfx", "*.p12", "id_rsa*", "auth.json", "inc_mysqli.php",
    "wp-config.php", ".htpasswd", "credentials.json",
];

pub const MAX_TEXT: u64 = 1024 * 1024;
pub const MAX_IMAGE: u64 = 2 * 1024 * 1024;
const MAX_ENTRIES: usize = 5000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entrada {
    pub nome: String,
    /// "pasta" ou "arquivo".
    pub tipo: &'static str,
    pub tamanho: u64,
    pub mtime: i64,
    /// Está na lista de ocultos (vendor, node_modules...).
    pub oculto: bool,
    /// Ignorado pelo .gitignore (aparece esmaecido).
    pub ignorado: bool,
}

/// `.git` nunca é aberto pelo painel: o `.git/config` pode ter o token do remoto.
fn no_git_dir(rel: &str) -> Result<(), String> {
    if rel.split(['/', '\\']).any(|p| p.trim().eq_ignore_ascii_case(".git")) {
        return Err("A pasta .git não é mostrada pelo painel.".into());
    }
    Ok(())
}

/// Conteúdo de uma pasta do projeto (`dir` relativo; "" = raiz).
pub fn tree(git_exe: Option<&Path>, www: &Path, pasta: &str, dir: &str) -> Result<Vec<Entrada>, String> {
    no_git_dir(dir)?;
    let base = super::resolver(www, pasta, "")?;
    let target = super::resolver(www, pasta, dir)?;
    if !target.is_dir() {
        return Err(format!("Não é uma pasta: {dir}"));
    }
    let rel = dir.trim().replace('\\', "/").trim_matches('/').to_string();
    let mut list: Vec<Entrada> = Vec::new();
    for e in fs::read_dir(&target).map_err(|e| e.to_string())?.flatten() {
        let Ok(meta) = e.metadata() else { continue };
        let nome = e.file_name().to_string_lossy().into_owned();
        if nome.eq_ignore_ascii_case(".git") {
            continue;
        }
        let caminho = if rel.is_empty() { nome.clone() } else { format!("{rel}/{nome}") };
        let low = caminho.to_lowercase();
        list.push(Entrada {
            tipo: if meta.is_dir() { "pasta" } else { "arquivo" },
            tamanho: if meta.is_dir() { 0 } else { meta.len() },
            mtime: super::mtime(&meta),
            oculto: OCULTOS.iter().any(|o| low == *o || low.ends_with(&format!("/{o}"))),
            ignorado: false,
            nome,
        });
    }
    list.sort_by(|a, b| b.tipo.cmp(a.tipo).then_with(|| a.nome.to_lowercase().cmp(&b.nome.to_lowercase())));
    list.truncate(MAX_ENTRIES);
    // .gitignore: uma chamada para a pasta inteira (nomes por stdin não dá com
    // o run sem shell, então vão como argumentos depois de "--").
    if let (Some(exe), true) = (git_exe, base.join(".git").exists() && !list.is_empty()) {
        let paths: Vec<String> =
            list.iter().map(|e| if rel.is_empty() { e.nome.clone() } else { format!("{rel}/{}", e.nome) }).collect();
        for chunk in paths.chunks(200) {
            let mut args = vec!["check-ignore", "--"];
            args.extend(chunk.iter().map(String::as_str));
            if let Ok((_, out)) = git::run_any(exe, &base, &args) {
                for line in out.lines() {
                    let name = line.trim().trim_end_matches('/').rsplit('/').next().unwrap_or("");
                    if let Some(e) = list.iter_mut().find(|e| e.nome == name) {
                        e.ignorado = true;
                    }
                }
            }
        }
    }
    Ok(list)
}

pub const MAX_FIND: usize = 500;

/// Busca por nome de arquivo no projeto (sem diferenciar maiúsculas), até 500
/// resultados. Pula `.git`, as pastas ocultas por padrão e links/junções.
pub fn find(www: &Path, pasta: &str, termo: &str) -> Result<Vec<String>, String> {
    let base = super::resolver(www, pasta, "")?;
    let termo = termo.trim().to_lowercase();
    if termo.chars().count() < 2 {
        return Err("Digite pelo menos 2 letras.".into());
    }
    let mut out = Vec::new();
    let mut stack = vec![(base, String::new())];
    while let Some((dir, rel)) = stack.pop() {
        let mut entries: Vec<_> = fs::read_dir(&dir).into_iter().flatten().flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            let nome = e.file_name().to_string_lossy().into_owned();
            let caminho = if rel.is_empty() { nome.clone() } else { format!("{rel}/{nome}") };
            let low = caminho.to_lowercase();
            if ft.is_dir() {
                let skip = nome.eq_ignore_ascii_case(".git") || OCULTOS.iter().any(|o| low == *o || low.ends_with(&format!("/{o}")));
                if !skip {
                    stack.push((e.path(), caminho));
                }
            } else if nome.to_lowercase().contains(&termo) {
                out.push(caminho);
                if out.len() >= MAX_FIND {
                    return Ok(out);
                }
            }
        }
    }
    out.sort_by_key(|c| c.to_lowercase());
    Ok(out)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Arquivo {
    /// "texto", "imagem" ou "binario".
    pub tipo: &'static str,
    /// Texto, ou data URL da imagem (até 2 MB).
    pub conteudo: Option<String>,
    pub mascarado: bool,
    pub truncado: bool,
    pub tamanho: u64,
    /// Nome da linguagem no highlight.js.
    pub linguagem: &'static str,
}

/// Casa `name` com um padrão simples (`.env*`, `*.pem` ou nome exato), sem diferenciar maiúsculas.
fn glob(pattern: &str, name: &str) -> bool {
    let (p, n) = (pattern.to_lowercase(), name.to_lowercase());
    match (p.strip_prefix('*'), p.strip_suffix('*')) {
        (Some(suffix), _) => n.ends_with(suffix),
        (_, Some(prefix)) => n.starts_with(prefix),
        _ => n == p,
    }
}

pub fn is_sensitive(name: &str) -> bool {
    SENSIVEIS.iter().any(|p| glob(p, name))
}

/// Máscara conforme o tipo: em PHP sensível (`inc_mysqli.php`, `wp-config.php`)
/// também esconde todo texto entre aspas, por causa de `define('DB_PASSWORD', 'x')`
/// e `mysqli_connect("host", "user", "senha")`.
pub fn mask_named(name: &str, text: &str) -> String {
    let m = mask(text);
    if !name.to_lowercase().ends_with(".php") {
        return m;
    }
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r#"'(?:[^'\\]|\\.)*'|"(?:[^"\\]|\\.)*""#).unwrap());
    m.lines()
        .map(|l| {
            let t = l.trim_start();
            if t.starts_with("//") || t.starts_with('#') || t.starts_with('*') || t.starts_with("/*") {
                l.to_string()
            } else {
                re.replace_all(l, "'••••'").into_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Troca os valores depois de `=` ou `:` por `••••` (comentários ficam).
pub fn mask(text: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^(\s*[^\s#;/][^=:]*?\s*[=:]\s*)(\S.*)$").unwrap());
    let mut out: Vec<String> = Vec::new();
    let mut in_key = false;
    for line in text.lines() {
        // Blocos PEM: só os marcadores ficam visíveis.
        if line.starts_with("-----BEGIN") {
            in_key = true;
            out.push(line.to_string());
            continue;
        }
        if line.starts_with("-----END") {
            in_key = false;
            out.push(line.to_string());
            continue;
        }
        if in_key {
            out.push("••••".into());
            continue;
        }
        out.push(match re.captures(line) {
            Some(c) => format!("{}••••", &c[1]),
            None => line.to_string(),
        });
    }
    out.join("\n")
}

fn ext_of(name: &str) -> String {
    name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default()
}

fn image_mime(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "bmp" => "image/bmp",
        _ => return None,
    })
}

/// Nome da linguagem no highlight.js pela extensão (ou pelo nome do arquivo).
pub fn language(name: &str) -> &'static str {
    let low = name.to_lowercase();
    if low.starts_with(".env") || low == ".htaccess" || low.ends_with(".conf") {
        return "ini";
    }
    match ext_of(name).as_str() {
        "php" | "phtml" => "php",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "ts" | "tsx" => "typescript",
        "vue" | "html" | "htm" | "xml" | "svg" => "xml",
        "css" => "css",
        "scss" | "sass" => "scss",
        "sql" => "sql",
        "json" => "json",
        "md" => "markdown",
        "ini" | "env" | "cfg" => "ini",
        "py" => "python",
        "sh" => "bash",
        "bat" | "cmd" => "dos",
        "yml" | "yaml" => "yaml",
        "diff" | "patch" => "diff",
        _ => "plaintext",
    }
}

/// 0x80–0x9F do Windows-1252 (o resto coincide com o Latin-1).
const CP1252: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}',
    '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
];

/// Texto em UTF-8; se não for, lê como Windows-1252 (projetos antigos em PHP).
/// `cortado`: o arquivo foi lido só até o limite e pode terminar no meio de um caractere.
pub fn decode(bytes: &[u8], cortado: bool) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(e) if cortado && e.error_len().is_none() => String::from_utf8_lossy(&bytes[..e.valid_up_to()]).into_owned(),
        Err(_) => bytes.iter().map(|&b| if (0x80..0xa0).contains(&b) { CP1252[(b - 0x80) as usize] } else { b as char }).collect(),
    }
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Conteúdo de um arquivo do projeto para o visualizador.
pub fn file(www: &Path, pasta: &str, caminho: &str, revelar: bool) -> Result<Arquivo, String> {
    no_git_dir(caminho)?;
    let path = super::resolver(www, pasta, caminho)?;
    if !path.is_file() {
        return Err(format!("Não é um arquivo: {caminho}"));
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tamanho = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let mut arq = Arquivo { tipo: "texto", conteudo: None, mascarado: false, truncado: false, tamanho, linguagem: language(&name) };
    if let Some(mime) = image_mime(&ext_of(&name)) {
        arq.tipo = "imagem";
        if tamanho <= MAX_IMAGE {
            let bytes = fs::read(&path).map_err(|e| e.to_string())?;
            arq.conteudo = Some(format!("data:{mime};base64,{}", base64(&bytes)));
        }
        return Ok(arq);
    }
    let mut bytes = Vec::new();
    fs::File::open(&path)
        .and_then(|f| f.take(MAX_TEXT).read_to_end(&mut bytes))
        .map_err(|e| format!("Não foi possível ler {caminho}: {e}"))?;
    if bytes[..bytes.len().min(8000)].contains(&0) {
        arq.tipo = "binario";
        return Ok(arq);
    }
    arq.truncado = tamanho > MAX_TEXT;
    let text = decode(&bytes, arq.truncado);
    if is_sensitive(&name) && !revelar {
        arq.mascarado = true;
        arq.conteudo = Some(mask_named(&name, &text));
    } else {
        arq.conteudo = Some(text);
    }
    Ok(arq)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_secrets() {
        let env = "# comentário\nAPP_NAME=Loja\nDB_PASSWORD=s3gr3d0\nVAZIO=\n  TOKEN : abc\n$senha = 'x';\n";
        let m = mask(env);
        assert!(!m.contains("s3gr3d0") && !m.contains("abc") && !m.contains("'x'"));
        assert!(m.contains("# comentário") && m.contains("DB_PASSWORD=••••") && m.contains("VAZIO="));
        let pem = mask("-----BEGIN PRIVATE KEY-----\nMIIEv\n-----END PRIVATE KEY-----");
        assert_eq!(pem, "-----BEGIN PRIVATE KEY-----\n••••\n-----END PRIVATE KEY-----");
        assert!(is_sensitive(".env") && is_sensitive(".env.production") && is_sensitive("SERVER.KEY"));
        assert!(is_sensitive("inc_mysqli.php") && !is_sensitive("index.php") && !is_sensitive("env.js"));
        let php = mask_named(
            "inc_mysqli.php",
            "<?php\n// conexão\ndefine('DB_PASS', 's3nha');\n$c = mysqli_connect(\"localhost\", \"root\", \"0utra\");\n",
        );
        assert!(!php.contains("s3nha") && !php.contains("0utra") && php.contains("// conexão"), "{php}");
    }

    #[test]
    fn languages_and_base64() {
        assert_eq!(language("App.vue"), "xml");
        assert_eq!(language(".env.example"), "ini");
        assert_eq!(language("x.unknown"), "plaintext");
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
        assert_eq!(decode(&[0x63, 0xe7, 0xe3, 0x6f], false), "cção");
        assert_eq!(decode(&[0x93, 0x6f, 0x94, 0x96, 0x80], false), "“o”–€");
        assert_eq!(decode(&[0x61, 0xe7], false), "aç"); // Latin-1 inteiro terminando em byte alto
        assert_eq!(decode("aç".as_bytes()[..2].as_ref(), true), "a"); // cortado no meio do ç
    }

    #[test]
    fn reads_tree_and_files_inside_project() {
        let www = std::env::temp_dir().join("jjphpmy-painel-files");
        let _ = fs::remove_dir_all(&www);
        let p = www.join("loja");
        fs::create_dir_all(p.join("vendor")).unwrap();
        fs::create_dir_all(p.join("src")).unwrap();
        fs::write(p.join(".env"), "DB_PASSWORD=segredo\n").unwrap();
        fs::write(p.join("src").join("a.php"), "<?php echo 'ação';").unwrap();
        fs::write(p.join("logo.png"), [0x89, b'P', b'N', b'G']).unwrap();
        fs::write(p.join("bin.dat"), [1, 0, 2]).unwrap();
        fs::write(p.join("vendor").join("big.php"), "x").unwrap();
        fs::write(p.join("grande.txt"), "x".repeat(MAX_TEXT as usize + 10)).unwrap();

        let t = tree(None, &www, "loja", "").unwrap();
        assert_eq!(t[0].tipo, "pasta");
        assert!(t.iter().find(|e| e.nome == "vendor").unwrap().oculto);
        assert!(!t.iter().find(|e| e.nome == "src").unwrap().oculto);

        let env = file(&www, "loja", ".env", false).unwrap();
        assert!(env.mascarado && !env.conteudo.unwrap().contains("segredo"));
        assert!(file(&www, "loja", ".env", true).unwrap().conteudo.unwrap().contains("segredo"));
        let php = file(&www, "loja", "src/a.php", false).unwrap();
        assert_eq!((php.linguagem, php.conteudo.as_deref()), ("php", Some("<?php echo 'ação';")));
        assert!(file(&www, "loja", "logo.png", false).unwrap().conteudo.unwrap().starts_with("data:image/png;base64,"));
        assert_eq!(file(&www, "loja", "bin.dat", false).unwrap().tipo, "binario");
        let big = file(&www, "loja", "grande.txt", false).unwrap();
        assert!(big.truncado && big.conteudo.unwrap().len() == MAX_TEXT as usize);
        assert!(file(&www, "loja", "../loja/.env", false).is_ok());
        assert!(file(&www, "loja", "..\\..\\Windows\\win.ini", false).is_err());
        assert!(tree(None, &www, "loja", "src/a.php").is_err());
        assert_eq!(find(&www, "loja", "A.PH").unwrap(), ["src/a.php"]);
        assert!(find(&www, "loja", "big").unwrap().is_empty()); // vendor fica de fora
        assert!(find(&www, "loja", "a").is_err());
        fs::create_dir_all(p.join(".git")).unwrap();
        fs::write(p.join(".git").join("config"), "url = https://u:TOKEN@x/y").unwrap();
        assert!(file(&www, "loja", ".git/config", false).is_err());
        assert!(file(&www, "loja", ".GIT\\config", false).is_err());
        assert!(tree(None, &www, "loja", ".git").is_err());
        assert!(!tree(None, &www, "loja", "").unwrap().iter().any(|e| e.nome == ".git"));
        let _ = fs::remove_dir_all(&www);
    }
}
