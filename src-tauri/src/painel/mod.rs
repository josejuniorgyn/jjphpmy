//! Painel de projetos: visão geral das pastas do Document Root (stack, git,
//! arquivos). O `scanner` faz a varredura pesada e grava um cache JSON em
//! `cache\painel\`, lido pela aba "Painel" do app (e, mais tarde, pela página web).
//!
//! Regra de segurança: tudo que vem da interface é só o **nome** da pasta do
//! projeto e caminhos **relativos**; o caminho absoluto é montado aqui, a partir
//! do `document_root`, e conferido por [`resolver`].

pub mod acoes;
pub mod deploy;
pub mod files;
pub mod git;
pub mod ia;
pub mod ia_run;
pub mod link;
pub mod orquestrador;
pub mod scanner;
pub mod similar;

use crate::confgen::Layout;
use std::fs;
use std::path::{Path, PathBuf};

/// Pastas de www que não são projetos: ocultas (`.git`, `.vscode`) e as do
/// próprio JJPHPMY (`_jjphpmy`, onde fica o painel web).
pub fn ignored_folder(name: &str) -> bool {
    name.starts_with('.') || name.to_lowercase().starts_with("_jjphpmy")
}

/// Quantos níveis abaixo de www um repositório git pode estar para virar
/// projeto (`meucliente/sistema/backend` = 3 partes).
pub const MAX_PARTES: usize = 4;

/// Identificador de projeto vindo da interface: o nome de uma subpasta de www
/// ou, para repositórios git em subpastas, o caminho com `/` (`meucliente/sistema/backend`).
/// Cada parte é conferida: sem `\`, `:`, `..`, nem começar com `.`; a primeira
/// também não pode ser `_jjphpmy`.
pub fn valid_folder(name: &str) -> Result<(), String> {
    let partes: Vec<&str> = name.split('/').collect();
    let bad = name.trim().is_empty()
        || name.len() > 400
        || partes.len() > MAX_PARTES
        || ignored_folder(partes[0])
        || partes.iter().any(|p| {
            p.trim().is_empty() || p.len() > 200 || p.contains(['\\', ':', '\0']) || p.contains("..") || p.starts_with('.')
        });
    if bad {
        return Err(format!("Nome de projeto inválido: {name}"));
    }
    Ok(())
}

/// `true` se `target` está dentro de `base` (ou é a própria), sem diferenciar
/// maiúsculas, como o Windows. Os dois já vêm de `canonicalize`.
fn inside(base: &Path, target: &Path) -> bool {
    let b = base.to_string_lossy().to_lowercase();
    let t = target.to_string_lossy().to_lowercase();
    let b = b.trim_end_matches('\\');
    t == b || t.starts_with(&format!("{b}\\"))
}

/// Caminho absoluto de `rel` dentro do projeto `pasta`, que precisa existir.
/// Recusa nomes inválidos, caminhos absolutos ou com unidade (`C:`), `..` que
/// saia do projeto e links/junções que apontem para fora dele.
pub fn resolver(www: &Path, pasta: &str, rel: &str) -> Result<PathBuf, String> {
    valid_folder(pasta)?;
    let base = www
        .join(pasta)
        .canonicalize()
        .ok()
        .filter(|p| p.is_dir())
        .ok_or_else(|| format!("Projeto não encontrado: {pasta}"))?;
    // O nome real (depois do canonicalize) também passa pela regra: um nome
    // curto 8.3 como `_JJPHP~1` não pode abrir a pasta do JJPHPMY.
    let topo = pasta.split('/').next().unwrap_or(pasta);
    let topo_real = www.join(topo).canonicalize().ok();
    let ignorado = |p: Option<&Path>| p.and_then(|p| p.file_name()).is_some_and(|n| ignored_folder(&n.to_string_lossy()));
    if ignorado(Some(&base)) || ignorado(topo_real.as_deref()) {
        return Err(format!("Nome de projeto inválido: {pasta}"));
    }
    let rel = rel.trim().replace('/', "\\");
    let rel = rel.trim_start_matches('\\');
    if rel.contains([':', '\0']) {
        return Err(format!("Caminho inválido: {rel}"));
    }
    if rel.is_empty() {
        return Ok(base);
    }
    let target = base.join(rel).canonicalize().map_err(|_| format!("Arquivo não encontrado: {rel}"))?;
    if !inside(&base, &target) {
        return Err("Caminho fora do projeto.".into());
    }
    Ok(target)
}

/// Caminho relativo vindo da interface para usar com o git (o arquivo pode já
/// não existir, então não dá para usar o `resolver`): só barras normais, sem
/// unidade, sem `..` e sem começar com `-` (seria lido como opção).
/// Caminho para programas externos (VS Code, Explorer, terminal): sem o
/// prefixo `\\?\` que o `canonicalize` do Windows põe (`\\?\UNC\srv\x` vira
/// `\\srv\x`). O VS Code abria `\\?\C:\jjphpmy\www\...` como caminho estranho.
pub fn caminho_normal(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{unc}"));
    }
    match s.strip_prefix(r"\\?\") {
        Some(resto) => PathBuf::from(resto),
        None => p.to_path_buf(),
    }
}

pub fn valid_rel(rel: &str) -> Result<String, String> {
    let r = rel.trim().replace('\\', "/");
    let bad = r.is_empty()
        || r.len() > 1000
        || r.starts_with('/')
        || r.starts_with('-')
        || r.contains([':', '\0'])
        || r.split('/').any(|p| p == ".." || p.is_empty());
    if bad {
        return Err(format!("Caminho inválido: {rel}"));
    }
    Ok(r)
}

/// `C:\jjphpmy\cache\painel`.
pub fn cache_dir(layout: &Layout) -> PathBuf {
    layout.dir(&["cache", "painel"])
}

/// `C:\jjphpmy\etc\painel\nao-projetos.json`: pastas de www que o usuário marcou
/// como "não é projeto". Arquivo próprio (e não o jjphpmy.json) porque o app e a
/// página web gravam nele; os dois gravam de forma atômica.
pub fn nao_projetos_file(layout: &Layout) -> PathBuf {
    layout.dir(&["etc", "painel", "nao-projetos.json"])
}

pub fn nao_projetos(layout: &Layout) -> Vec<String> {
    fs::read(nao_projetos_file(layout))
        .ok()
        .and_then(|b| serde_json::from_slice::<Vec<String>>(&b).ok())
        .unwrap_or_default()
}

/// Marca (`projeto = false`) ou desmarca uma pasta como "não é projeto".
pub fn set_projeto(layout: &Layout, pasta: &str, projeto: bool) -> Result<(), String> {
    valid_folder(pasta)?;
    let mut list = nao_projetos(layout);
    list.retain(|p| !p.eq_ignore_ascii_case(pasta));
    if !projeto {
        list.push(pasta.to_string());
    }
    list.sort_by_key(|p| p.to_lowercase());
    let json = serde_json::to_vec_pretty(&list).map_err(|e| e.to_string())?;
    write_atomic(&nao_projetos_file(layout), &json)
}

/// Grava de forma atômica (arquivo temporário + rename), para quem lê ao mesmo
/// tempo (o PHP do painel web) nunca pegar o arquivo pela metade.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("Não foi possível criar {}: {e}", dir.display()))?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, bytes).map_err(|e| format!("Não foi possível gravar {}: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| format!("Não foi possível gravar {}: {e}", path.display()))
}

/// Segundos desde 1970 (UTC).
pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// `mtime` em segundos desde 1970.
pub fn mtime(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("jjphpmy-painel-{name}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn folder_rules() {
        assert!(ignored_folder(".git") && ignored_folder("_jjphpmy") && ignored_folder("_JJPHPMY-old"));
        assert!(!ignored_folder("meucliente_site") && !ignored_folder("_outra"));
        for bad in ["", " ", "..", "a\\b", "C:", "_jjphpmy", ".env", "x..y", "a//b", "a/../b", "/a", "a/", "a/.git", "_jjphpmy/x", "a/b/c/d/e"] {
            assert!(valid_folder(bad).is_err(), "{bad}");
        }
        assert!(valid_folder("Loja Nova ção").is_ok());
        assert!(valid_folder("meucliente/sistema/backend").is_ok());
    }

    #[test]
    fn resolver_stays_inside_project() {
        let www = temp("resolver");
        let proj = www.join("Meu Projeto ção");
        fs::create_dir_all(proj.join("src")).unwrap();
        fs::write(proj.join("src").join("a.php"), "<?php").unwrap();
        fs::create_dir_all(www.join("outro")).unwrap();
        fs::write(www.join("outro").join("segredo.txt"), "x").unwrap();

        let ok = resolver(&www, "Meu Projeto ção", "src/a.php").unwrap();
        assert!(ok.ends_with("a.php"));
        assert!(resolver(&www, "Meu Projeto ção", "").unwrap().is_dir());
        assert!(resolver(&www, "Meu Projeto ção", "src\\..\\src\\a.php").is_ok());
        for bad in [
            "..\\..\\Windows\\win.ini",
            "../outro/segredo.txt",
            "C:\\Windows",
            "C:/Windows/win.ini",
            "%2e%2e/outro/segredo.txt",
            "/",
            "src/a.php:stream",
        ] {
            let r = resolver(&www, "Meu Projeto ção", bad);
            assert!(r.is_err() || r.as_ref().is_ok_and(|p| p.is_dir() && p.ends_with("Meu Projeto ção")), "{bad}: {r:?}");
        }
        assert!(resolver(&www, "Meu Projeto ção", "../outro/segredo.txt").is_err());
        assert!(resolver(&www, "..", "").is_err());
        // Projeto em subpasta (repositório git dentro de outra pasta).
        fs::create_dir_all(www.join("meucliente").join("api")).unwrap();
        assert!(resolver(&www, "meucliente/api", "").unwrap().ends_with("api"));
        assert!(resolver(&www, "meucliente/api", "../../outro/segredo.txt").is_err());
        assert!(resolver(&www, "nao-existe", "").is_err());

        // Junção (não precisa de administrador) apontando para fora do projeto.
        let link = proj.join("atalho");
        let st = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(www.join("outro"))
            .output()
            .unwrap();
        assert!(st.status.success(), "mklink falhou");
        assert!(resolver(&www, "Meu Projeto ção", "atalho/segredo.txt").is_err());
        let _ = fs::remove_dir(&link);
        let _ = fs::remove_dir_all(&www);
    }

    #[test]
    fn marks_folders_as_not_project() {
        let layout = Layout { base: temp("nao-projetos") };
        assert!(nao_projetos(&layout).is_empty());
        set_projeto(&layout, "organiza_privado", false).unwrap();
        set_projeto(&layout, "Arquivos", false).unwrap();
        set_projeto(&layout, "ARQUIVOS", false).unwrap(); // sem repetir
        assert_eq!(nao_projetos(&layout), ["ARQUIVOS", "organiza_privado"]);
        set_projeto(&layout, "arquivos", true).unwrap();
        assert_eq!(nao_projetos(&layout), ["organiza_privado"]);
        assert!(set_projeto(&layout, "../x", false).is_err());
        let _ = fs::remove_dir_all(&layout.base);
    }

    #[test]
    fn normal_path_for_external_programs() {
        assert_eq!(caminho_normal(Path::new(r"\\?\C:\jjphpmy\www\meucliente\backend")), PathBuf::from(r"C:\jjphpmy\www\meucliente\backend"));
        assert_eq!(caminho_normal(Path::new(r"\\?\UNC\servidor\www\x")), PathBuf::from(r"\\servidor\www\x"));
        assert_eq!(caminho_normal(Path::new(r"C:\a b")), PathBuf::from(r"C:\a b"));
    }

    #[test]
    fn valid_rel_for_git() {
        assert_eq!(valid_rel("src\\a b.php").unwrap(), "src/a b.php");
        for bad in ["", "/etc/passwd", "../x", "a/../../x", "C:/x", "-p", "a//b"] {
            assert!(valid_rel(bad).is_err(), "{bad}");
        }
    }
}
