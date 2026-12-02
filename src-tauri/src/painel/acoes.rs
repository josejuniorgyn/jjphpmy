//! Ações nativas do Painel (só no app): abrir no VS Code e abrir a pasta no
//! Explorer.
//!
//! Nada passa pelo `cmd.exe`: o VS Code é aberto pelo `Code.exe` (achado a
//! partir do `code.cmd`), com o caminho como argumento. A interface só manda o
//! nome da pasta; o caminho é montado pelo `resolver`.

use crate::config::Config;
use std::path::{Path, PathBuf};
use std::process::Command;

/// `bin\code.cmd` do VS Code: no PATH, na instalação do usuário ou na de todos.
pub fn find_code_cmd() -> Option<PathBuf> {
    let from_path = std::env::var_os("PATH")
        .and_then(|p| std::env::split_paths(&p).map(|d| d.join("code.cmd")).find(|p| p.is_file()));
    let local = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join(r"Programs\Microsoft VS Code\bin\code.cmd"));
    let global = std::env::var_os("ProgramFiles").map(|d| PathBuf::from(d).join(r"Microsoft VS Code\bin\code.cmd"));
    from_path.or(local.filter(|p| p.is_file())).or(global.filter(|p| p.is_file()))
}

/// `Code.exe` ao lado da pasta `bin` do `code.cmd`.
pub fn find_code_exe() -> Option<PathBuf> {
    find_code_cmd()?.parent()?.parent().map(|d| d.join("Code.exe")).filter(|p| p.is_file())
}

fn spawn(program: &Path, args: &[std::ffi::OsString]) -> Result<(), String> {
    Command::new(program)
        .args(args)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Não foi possível abrir {}: {e}", program.display()))
}

/// Abre o projeto (ou um arquivo dele, na linha) no VS Code. Sem VS Code, abre
/// o arquivo no editor de Configurações; sem arquivo, avisa.
pub fn open_vscode(cfg: &Config, pasta: &str, caminho: Option<&str>, linha: Option<u32>) -> Result<String, String> {
    let www = PathBuf::from(&cfg.settings.document_root);
    // Sem o \\?\ do canonicalize: o VS Code o trataria como parte do caminho.
    let dir = super::caminho_normal(&super::resolver(&www, pasta, "")?);
    let file = match caminho.filter(|c| !c.trim().is_empty()) {
        Some(c) => Some(super::caminho_normal(&super::resolver(&www, pasta, c)?)),
        None => None,
    };
    if let Some(code) = find_code_exe() {
        let mut args: Vec<std::ffi::OsString> = vec![dir.clone().into()];
        if let Some(f) = &file {
            // -g arquivo:linha abre o arquivo na linha, dentro da janela do projeto.
            let mut goto = f.clone().into_os_string();
            goto.push(format!(":{}", linha.unwrap_or(1).max(1)));
            args.extend(["-g".into(), goto]);
        }
        spawn(&code, &args)?;
        return Ok("Abrindo no VS Code...".into());
    }
    match file {
        Some(f) => {
            spawn(Path::new(&cfg.settings.editor), &[f.into()])?;
            Ok(format!("VS Code não encontrado: abrindo no editor de Configurações ({}).", cfg.settings.editor))
        }
        None => Err("VS Code não encontrado. Instale em https://code.visualstudio.com ou abra a pasta pelo botão \"Abrir pasta\".".into()),
    }
}

pub fn open_folder(cfg: &Config, pasta: &str) -> Result<(), String> {
    let dir = super::caminho_normal(&super::resolver(Path::new(&cfg.settings.document_root), pasta, "")?);
    spawn(Path::new("explorer.exe"), &[dir.into()])
}
