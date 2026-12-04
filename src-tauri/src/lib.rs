mod backup;
mod catalog;
mod confgen;
mod config;
mod deps;
mod envpath;
mod installer;
mod laragon;
mod ollama;
mod painel;
mod pix;
mod projects;
mod services;
mod ssl;
mod tray;
mod tunnel;
mod versions;
mod vhosts;
mod xdebug;

use catalog::Catalog;
use confgen::Layout;
use config::{base_path, Config, InstalledPackage, ServiceEntry, Settings};
use serde::Deserialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};

pub struct AppState {
    pub config: Mutex<Config>,
    pub catalog: Catalog,
    pub services: services::Manager,
    /// Túneis do "Compartilhar site" (cloudflared).
    pub tunnels: tunnel::Tunnels,
    /// Vigia da pasta www (hosts virtuais automáticos).
    pub watcher: Mutex<Option<notify::RecommendedWatcher>>,
}

fn toast(app: &AppHandle, msgs: &[String]) {
    if !msgs.is_empty() {
        let msg = msgs.join("\n");
        eprintln!("[jjphpmy] {msg}");
        let _ = app.emit("toast", msg);
    }
}

/// Depois de qualquer mudança (portas, pastas, versões): regrava os arquivos
/// de `etc\` e atualiza o PATH. Avisos e erros viram toast; não falha.
/// Não pode ser chamada com o lock da configuração preso.
fn refresh(app: &AppHandle, state: &AppState) {
    let cfg = {
        let mut cfg = state.config.lock().unwrap();
        if confgen::ensure_secret(&mut cfg) {
            let _ = cfg.save();
        }
        cfg.clone()
    };
    let mut msgs = Vec::new();
    // O httpd.conf/nginx.conf com SSL aponta para o certificado: ele vem antes.
    if ssl::any_enabled(&cfg) {
        if let Err(e) = ssl::ensure_server(&layout(), &vhosts::wanted_hosts(&cfg, &vhosts::sites(&cfg))) {
            msgs.push(format!("Certificado HTTPS não gerado: {e}"));
        }
    }
    match confgen::generate(&cfg, &Layout::system(), false) {
        Ok(r) if !r.kept.is_empty() => msgs.push(format!(
            "Estes arquivos foram editados por você e não foram atualizados: {}. \
             Use \"Recriar arquivos de configuração\" na aba Serviços e Portas para voltar ao padrão.",
            r.kept.join(", ")
        )),
        Ok(_) => {}
        Err(e) => msgs.push(format!("Arquivos de configuração não gerados: {e}")),
    }
    match envpath::sync(&cfg) {
        Ok(w) => msgs.extend(w),
        Err(e) => msgs.push(format!("PATH do Windows não atualizado: {e}")),
    }
    toast(app, &msgs);
    // Hosts virtuais numa thread: o arquivo hosts pode esperar o UAC.
    let handle = app.clone();
    std::thread::spawn(move || sync_sites(&handle));
}

/* ---------- Hosts virtuais (Etapa 6) ---------- */

/// Gera os `auto.*.conf`, reinicia Apache/Nginx se mudaram e atualiza o
/// arquivo hosts (com UAC). Se o usuário recusar o UAC, não pergunta de novo
/// até a lista de sites mudar.
fn sync_sites(app: &AppHandle) {
    static LOCK: Mutex<()> = Mutex::new(());
    static DECLINED: Mutex<Option<String>> = Mutex::new(None);
    static CA_DECLINED: Mutex<bool> = Mutex::new(false);
    let _guard = LOCK.lock().unwrap();
    let state = app.state::<AppState>();
    let cfg = state.config.lock().unwrap().clone();
    let list = vhosts::sites(&cfg);
    let mut msgs = Vec::new();

    // HTTPS: certificado com os nomes atuais (site novo = certificado novo).
    let mut cert_changed = false;
    if ssl::any_enabled(&cfg) {
        match ssl::ensure_server(&layout(), &vhosts::wanted_hosts(&cfg, &list)) {
            Ok(c) => cert_changed = c,
            Err(e) => msgs.push(format!("Certificado HTTPS não gerado: {e}")),
        }
    }
    match vhosts::write_configs(&cfg, &layout(), &list) {
        Ok(mut changed) => {
            if cert_changed {
                changed = vec!["apache", "nginx"];
            }
            for server in changed.into_iter().filter(|s| state.services.is_running(s)) {
                state.services.stop(server);
                if let Err(e) = state.services.start(&cfg, &layout(), server) {
                    msgs.push(e);
                }
                services_changed(app);
            }
        }
        Err(e) => msgs.push(e),
    }
    if let Some(new) = vhosts::hosts_update(&vhosts::wanted_hosts(&cfg, &list)) {
        let mut declined = DECLINED.lock().unwrap();
        if declined.as_deref() != Some(new.as_str()) {
            match vhosts::write_hosts(&new, &layout()) {
                Ok(()) => *declined = None,
                Err(e) => {
                    msgs.push(e);
                    *declined = Some(new);
                }
            }
        }
    }
    // A CA precisa estar nas raízes confiáveis do usuário; o Windows pede confirmação.
    if ssl::any_enabled(&cfg) && !ssl::ca_trusted(&layout()) {
        let mut declined = CA_DECLINED.lock().unwrap();
        if !*declined {
            if let Err(e) = ssl::trust_ca(&layout()) {
                msgs.push(e);
                *declined = true;
            }
        }
    }
    toast(app, &msgs);
    let _ = app.emit("sites-changed", ());
    painel_deploy(app);
}

/// Instala/atualiza a página web do painel (www\_jjphpmy e, se puder, www\index.html).
fn painel_deploy(app: &AppHandle) {
    let cfg = app.state::<AppState>().config.lock().unwrap().clone();
    let layout = Layout::system();
    match painel::deploy::deploy(&cfg, &layout) {
        Ok(painel::deploy::Entrada::SoJjphpmy(motivo)) if cfg.settings.painel_web => {
            if painel::deploy::avisar_uma_vez(&layout, &motivo) {
                toast(app, &[format!("O Painel de Projetos está em http://localhost/_jjphpmy/ ({motivo}).")]);
            }
        }
        Ok(_) => {}
        Err(e) => eprintln!("[jjphpmy] painel web: {e}"),
    }
}

/// Vigia a pasta www: criar, renomear ou apagar uma subpasta atualiza os
/// hosts virtuais (com 1,5 s de espera para juntar vários eventos).
fn watch_www(app: &AppHandle) {
    use notify::Watcher;
    let state = app.state::<AppState>();
    let cfg = state.config.lock().unwrap().clone();
    let mut slot = state.watcher.lock().unwrap();
    *slot = None; // o vigia anterior para (e a thread dele termina)
    let root = std::path::PathBuf::from(&cfg.settings.document_root);
    let _ = std::fs::create_dir_all(&root);
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if res.is_ok() {
            let _ = tx.send(());
        }
    });
    let mut watcher = match watcher {
        Ok(w) => w,
        Err(e) => return eprintln!("[jjphpmy] não foi possível vigiar a pasta www: {e}"),
    };
    if let Err(e) = watcher.watch(&root, notify::RecursiveMode::NonRecursive) {
        return eprintln!("[jjphpmy] não foi possível vigiar {}: {e}", root.display());
    }
    *slot = Some(watcher);
    let handle = app.clone();
    std::thread::spawn(move || {
        let mut last = vhosts::sites(&cfg);
        while rx.recv().is_ok() {
            while rx.recv_timeout(std::time::Duration::from_millis(1500)).is_ok() {}
            let cfg = handle.state::<AppState>().config.lock().unwrap().clone();
            let now = vhosts::sites(&cfg);
            if now != last {
                last = now;
                sync_sites(&handle);
                painel_scan_bg(&handle, painel::scanner::Forcar::Nada);
            }
        }
    });
}

/* ---------- Backup (Etapa 8) ---------- */

/// Backup dos bancos rodando, com retenção. Demora: rode fora da interface.
pub fn do_backup(app: &AppHandle) -> Result<backup::Report, String> {
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock().unwrap();
    let state = app.state::<AppState>();
    let cfg = state.config.lock().unwrap().clone();
    let running = state.services.running_ids();
    let report = backup::run(&cfg, &layout(), &running, cfg.settings.backup_keep as usize)?;
    let _ = app.emit("backup-done", ());
    Ok(report)
}

/// Texto do resultado para o aviso na tela.
pub fn backup_message(r: &backup::Report) -> String {
    let mut msg = if r.file.is_empty() {
        "Nenhum backup feito: nenhum banco de dados está rodando.".to_string()
    } else {
        format!("Backup criado: {}\nIncluído: {}", r.file, r.included.join(", "))
    };
    if !r.skipped.is_empty() {
        msg += &format!("\nFicou de fora: {}", r.skipped.join("; "));
    }
    msg
}

#[tauri::command]
async fn backup_now(app: AppHandle) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || do_backup(&app).map(|r| backup_message(&r)))
        .await
        .map_err(|e| e.to_string())?
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct BackupInfo {
    count: usize,
    last: Option<String>,
    dir: String,
}

#[tauri::command]
fn backup_info() -> BackupInfo {
    let list = backup::list(&layout());
    BackupInfo {
        count: list.len(),
        last: list.first().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()),
        dir: backup::dir(&layout()).display().to_string(),
    }
}

/* ---------- Importar do Laragon / XAMPP e restaurar (Etapa 9) ---------- */

/// Lê os lugares padrão (C:\laragon e C:\xampp) e, se informada, a pasta
/// escolhida pelo usuário. Só leitura.
#[tauri::command]
async fn import_detect(path: Option<String>) -> Result<Vec<laragon::Detected>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut list: Vec<laragon::Detected> = laragon::DEFAULT_ROOTS
            .iter()
            .map(|(kind, root)| laragon::detect(std::path::Path::new(root), Some(kind)))
            .collect();
        if let Some(p) = path.filter(|p| !p.trim().is_empty()) {
            let p = std::path::PathBuf::from(p.trim());
            if !list.iter().any(|d| std::path::Path::new(&d.root) == p) {
                list.push(laragon::detect(&p, None));
            }
        }
        list
    })
    .await
    .map_err(|e| e.to_string())
}

/// Copia os sites e/ou importa os bancos da pasta `root` (Laragon ou XAMPP),
/// enviando o andamento no evento `import-log`.
#[tauri::command]
async fn import_run(app: AppHandle, root: String, www: bool, mysql: bool, password: String) -> Result<String, String> {
    static BUSY: AtomicBool = AtomicBool::new(false);
    if BUSY.swap(true, Ordering::SeqCst) {
        return Err("Já existe uma importação em andamento.".into());
    }
    let result = tauri::async_runtime::spawn_blocking(move || {
        let log = |msg: String| {
            let _ = app.emit("import-log", msg);
        };
        let root = std::path::PathBuf::from(&root);
        let found = laragon::detect(&root, None);
        if !found.found {
            return Err(format!("Nenhum Laragon ou XAMPP encontrado em {}.", root.display()));
        }
        // Só o banco da origem atrapalha (os arquivos de dados ficam em uso).
        if mysql && found.running.iter().any(|p| p.eq_ignore_ascii_case("mysqld.exe")) {
            return Err(format!(
                "Pare o MySQL/MariaDB do {} antes de importar. \
                 Os dois não devem rodar ao mesmo tempo: usam as portas 80 e 3306.",
                found.name
            ));
        }
        let state = app.state::<AppState>();
        let cfg = state.config.lock().unwrap().clone();
        let mut summary = Vec::new();
        if www {
            let dst = std::path::PathBuf::from(&cfg.settings.document_root);
            log(format!("Copiando {} para {} (arquivos que já existem não são sobrescritos)...", found.www, dst.display()));
            let s = laragon::copy_www(&found, &dst)?;
            log(s);
            summary.push(format!("Sites: {} itens de {} copiados para {}.", found.www_items, found.www, dst.display()));
        }
        if mysql {
            let m = found.mysql.as_ref().ok_or_else(|| format!("O {} não tem MySQL/MariaDB com dados.", found.name))?;
            let s = laragon::import_mysql(m, &cfg, &layout(), &state.services, &password, &log)?;
            services_changed(&app);
            summary.push(s);
        }
        log("Concluído.".into());
        Ok(summary.join("\n"))
    })
    .await
    .map_err(|e| e.to_string());
    BUSY.store(false, Ordering::SeqCst);
    result?
}

/* ---------- PHP: Xdebug, extensões e PHP por site (v0.4.0) ---------- */

/// PHPs que usam o php.ini gerado: os ativos (TS/NTS) e os escolhidos por site.
fn php_targets(cfg: &Config) -> Vec<InstalledPackage> {
    let mut list: Vec<InstalledPackage> = cfg.installed.iter().filter(|p| p.id == "php" && p.active).cloned().collect();
    for (_, _, p) in confgen::site_php_ports(cfg) {
        if !list.iter().any(|x| x.same(&p.id, &p.version, p.variant.as_deref())) {
            list.push(p.clone());
        }
    }
    list
}

/// Liga ou desliga o Xdebug. Ao ligar, baixa a DLL certa para cada PHP.
#[tauri::command]
async fn set_xdebug(app: AppHandle, enabled: bool) -> Result<String, String> {
    let cfg = app.state::<AppState>().config.lock().unwrap().clone();
    let mut msgs = Vec::new();
    if enabled {
        let phps = php_targets(&cfg);
        if phps.is_empty() {
            return Err("Instale o PHP na aba Pacotes antes de ligar o Xdebug.".into());
        }
        msgs.extend(xdebug::ensure(&phps).await?);
    }
    {
        let state = app.state::<AppState>();
        let mut cfg = state.config.lock().unwrap();
        cfg.settings.xdebug = enabled;
        cfg.save()?;
    }
    let state = app.state::<AppState>();
    refresh(&app, &state);
    restart_hint(&app, &state, &["apache", "nginx"]);
    msgs.push(if enabled {
        "Xdebug ligado (porta 9003, modo trigger: use a extensão do navegador ou XDEBUG_TRIGGER).".into()
    } else {
        "Xdebug desligado.".into()
    });
    Ok(msgs.join("\n"))
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct PhpExtensions {
    /// PHP de onde a lista foi lida ("8.3.36-1 TS").
    php: String,
    available: Vec<String>,
    enabled: Vec<String>,
    /// true = usando a lista padrão do JJPHPMY.
    default: bool,
}

/// Extensões disponíveis (DLLs em `ext\`) do PHP principal e as ligadas.
#[tauri::command]
fn php_extensions(state: State<AppState>) -> Result<PhpExtensions, String> {
    let cfg = state.config.lock().unwrap().clone();
    let php = php_targets(&cfg).into_iter().next().ok_or("Instale o PHP na aba Pacotes.")?;
    let mut available: Vec<String> = std::fs::read_dir(std::path::Path::new(&php.path).join("ext"))
        .map_err(|e| e.to_string())?
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            let name = n.strip_prefix("php_")?.strip_suffix(".dll")?.to_string();
            // Xdebug tem opção própria; dl_test e zend_test são só para testes do PHP.
            (!["xdebug", "dl_test", "zend_test", "opcache"].contains(&name.as_str())).then_some(name)
        })
        .collect();
    available.sort();
    let enabled = match &cfg.settings.php_extensions {
        Some(list) => list.clone(),
        None => confgen::PHP_EXTENSIONS.iter().map(|s| s.to_string()).collect(),
    };
    Ok(PhpExtensions {
        php: format!("{} {}", php.version, php.variant.as_deref().unwrap_or("ts").to_uppercase()),
        available,
        enabled,
        default: cfg.settings.php_extensions.is_none(),
    })
}

/// Grava as extensões escolhidas (`None` volta à lista padrão) e refaz o php.ini.
#[tauri::command]
fn save_php_extensions(app: AppHandle, state: State<AppState>, list: Option<Vec<String>>) -> Result<(), String> {
    {
        let mut cfg = state.config.lock().unwrap();
        cfg.settings.php_extensions = list;
        cfg.save()?;
    }
    refresh(&app, &state);
    restart_hint(&app, &state, &["apache", "nginx"]);
    Ok(())
}

/// PHP de um site (`key` = "versão-variante"; `None` = PHP padrão).
#[tauri::command]
fn set_site_php(app: AppHandle, state: State<AppState>, host: String, key: Option<String>) -> Result<(), String> {
    {
        let mut cfg = state.config.lock().unwrap();
        match key.filter(|k| !k.is_empty()) {
            Some(k) => {
                if !cfg.installed.iter().any(|p| p.id == "php" && confgen::php_key(p) == k) {
                    return Err(format!("O PHP {k} não está instalado."));
                }
                cfg.site_php.insert(host, k);
            }
            None => {
                cfg.site_php.remove(&host);
            }
        }
        cfg.save()?;
    }
    // refresh regrava os php.ini e os auto.*.conf; sync_sites reinicia o servidor web.
    refresh(&app, &state);
    Ok(())
}

/* ---------- Painel de Projetos ---------- */

const SEM_GIT: &str = "Git não instalado. Instale o Git na aba Pacotes.";

/// Roda `f` fora da thread da interface.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

fn painel_ctx(app: &AppHandle) -> (Config, std::path::PathBuf) {
    let cfg = app.state::<AppState>().config.lock().unwrap().clone();
    let www = std::path::PathBuf::from(&cfg.settings.document_root);
    (cfg, www)
}

/// Varre os projetos com o evento `painel-progresso` e avisa `projects-changed` no fim.
fn painel_scan(app: &AppHandle, forcar: painel::scanner::Forcar) -> Result<painel::scanner::Painel, String> {
    let (cfg, _) = painel_ctx(app);
    let h = app.clone();
    let progress = move |feitos: usize, total: usize| {
        let _ = h.emit("painel-progresso", serde_json::json!({ "feitos": feitos, "total": total }));
    };
    let r = painel::scanner::scan(&cfg, &Layout::system(), forcar, &progress);
    if r.is_ok() {
        let _ = app.emit("projects-changed", ());
    }
    r
}

/// Já há uma varredura em segundo plano na fila: não cria outra.
static PAINEL_PENDENTE: AtomicBool = AtomicBool::new(false);

fn painel_scan_bg(app: &AppHandle, forcar: painel::scanner::Forcar) {
    if PAINEL_PENDENTE.swap(true, Ordering::SeqCst) {
        return;
    }
    let h = app.clone();
    std::thread::spawn(move || {
        // Libera antes de varrer: mudanças durante a varredura pedem outra.
        PAINEL_PENDENTE.store(false, Ordering::SeqCst);
        if let Err(e) = painel_scan(&h, forcar) {
            eprintln!("[jjphpmy] painel: {e}");
        }
    });
}

fn nao_projetos_mais_novo(gerado_em: i64) -> bool {
    std::fs::metadata(painel::nao_projetos_file(&Layout::system()))
        .map(|m| painel::mtime(&m) > gerado_em)
        .unwrap_or(false)
}

/// Painel geral pelo cache (rápido). Cache com mais de 5 minutos é devolvido
/// na hora e atualizado em segundo plano; sem cache, varre agora.
#[tauri::command]
async fn painel_overview(app: AppHandle) -> Result<painel::scanner::Painel, String> {
    blocking(move || match painel::scanner::load(&Layout::system(), &painel_ctx(&app).0) {
        // A página web mudou a lista de "não é projeto" depois da última varredura.
        Some(p) if nao_projetos_mais_novo(p.gerado_em) => painel_scan(&app, painel::scanner::Forcar::Nada),
        Some(mut p) => {
            let now = painel::now();
            if now - p.gerado_em > 300 {
                painel_scan_bg(&app, painel::scanner::Forcar::Nada);
            }
            painel::scanner::summarize(&mut p, now);
            Ok(p)
        }
        None => painel_scan(&app, painel::scanner::Forcar::Nada),
    })
    .await
}

/// Botão "Atualizar": todos os projetos ou só um.
#[tauri::command]
async fn painel_rescan(app: AppHandle, pasta: Option<String>) -> Result<painel::scanner::Painel, String> {
    blocking(move || {
        let forcar = match pasta {
            Some(p) => {
                painel::valid_folder(&p)?;
                painel::scanner::Forcar::Pasta(p)
            }
            None => painel::scanner::Forcar::Todos,
        };
        painel_scan(&app, forcar)
    })
    .await
}

/// Marca ou desmarca uma pasta de www como projeto (`etc\painel\nao-projetos.json`).
#[tauri::command]
async fn painel_set_projeto(app: AppHandle, pasta: String, projeto: bool) -> Result<painel::scanner::Painel, String> {
    blocking(move || {
        painel::set_projeto(&Layout::system(), &pasta, projeto)?;
        painel_scan(&app, painel::scanner::Forcar::Pasta(pasta))
    })
    .await
}

#[tauri::command]
async fn painel_project(app: AppHandle, pasta: String) -> Result<painel::scanner::Detalhe, String> {
    blocking(move || {
        let (cfg, www) = painel_ctx(&app);
        painel::resolver(&www, &pasta, "")?;
        let find = |p: painel::scanner::Painel| p.projetos.into_iter().find(|x| x.pasta == pasta);
        let projeto = match painel::scanner::load(&Layout::system(), &cfg).and_then(find) {
            Some(p) => p,
            None => painel_scan(&app, painel::scanner::Forcar::Pasta(pasta.clone()))
                .ok()
                .and_then(find)
                .ok_or_else(|| format!("Projeto não encontrado: {pasta}"))?,
        };
        Ok(painel::scanner::detail(&cfg, projeto))
    })
    .await
}

#[tauri::command]
async fn painel_commits(
    app: AppHandle,
    pasta: String,
    branch: Option<String>,
    skip: u32,
    limite: u32,
    busca: Option<String>,
    autor: Option<String>,
) -> Result<painel::git::PaginaCommits, String> {
    blocking(move || {
        let (cfg, www) = painel_ctx(&app);
        let dir = painel::resolver(&www, &pasta, "")?;
        let exe = painel::git::find(&cfg).ok_or(SEM_GIT)?;
        painel::git::commits(&exe, &dir, branch.as_deref(), skip, limite, busca.as_deref(), autor.as_deref())
    })
    .await
}

#[tauri::command]
async fn painel_commit_files(app: AppHandle, pasta: String, hash: String) -> Result<Vec<painel::git::Mudanca>, String> {
    blocking(move || {
        let (cfg, www) = painel_ctx(&app);
        let dir = painel::resolver(&www, &pasta, "")?;
        painel::git::commit_files(&painel::git::find(&cfg).ok_or(SEM_GIT)?, &dir, &hash)
    })
    .await
}

#[tauri::command]
async fn painel_commit_diff(
    app: AppHandle,
    pasta: String,
    hash: String,
    caminho: String,
    revelar: bool,
) -> Result<painel::git::Diff, String> {
    blocking(move || {
        let (cfg, www) = painel_ctx(&app);
        let dir = painel::resolver(&www, &pasta, "")?;
        painel::git::commit_diff(&painel::git::find(&cfg).ok_or(SEM_GIT)?, &dir, &hash, &caminho, revelar)
    })
    .await
}

#[tauri::command]
async fn painel_tree(app: AppHandle, pasta: String, dir: String) -> Result<Vec<painel::files::Entrada>, String> {
    blocking(move || {
        let (cfg, www) = painel_ctx(&app);
        painel::files::tree(painel::git::find(&cfg).as_deref(), &www, &pasta, &dir)
    })
    .await
}

#[tauri::command]
async fn painel_stats(app: AppHandle, pasta: String) -> Result<painel::git::Stats, String> {
    blocking(move || {
        let (cfg, www) = painel_ctx(&app);
        let dir = painel::resolver(&www, &pasta, "")?;
        painel::git::stats(&painel::git::find(&cfg).ok_or(SEM_GIT)?, &dir)
    })
    .await
}

/// Compara os arquivos de dois projetos (idênticos, diferentes, só em um).
#[tauri::command]
async fn painel_compare(app: AppHandle, a: String, b: String) -> Result<painel::similar::Comparacao, String> {
    blocking(move || {
        let (_, www) = painel_ctx(&app);
        painel::resolver(&www, &a, "")?;
        painel::resolver(&www, &b, "")?;
        let hashes = painel::similar::load_hashes(&Layout::system());
        let get = |p: &str| hashes.get(p).ok_or_else(|| format!("Sem impressão digital de {p}: clique em Atualizar."));
        Ok(painel::similar::comparar(get(&a)?, get(&b)?))
    })
    .await
}

/// Famílias manuais (o que o usuário decidiu na aba Semelhantes).
#[tauri::command]
fn painel_families() -> painel::similar::Familias {
    painel::similar::load_familias(&Layout::system())
}

/// Grava as famílias manuais e refaz a semelhança.
#[tauri::command]
async fn painel_save_families(app: AppHandle, familias: painel::similar::Familias) -> Result<painel::scanner::Painel, String> {
    blocking(move || {
        let (cfg, _) = painel_ctx(&app);
        painel::similar::save_familias(&Layout::system(), &familias)?;
        let p = painel::scanner::recompute(&cfg, &Layout::system())?;
        let _ = app.emit("projects-changed", ());
        Ok(p)
    })
    .await
}

/* Ações nativas (só no app). */

#[tauri::command]
async fn painel_open_vscode(app: AppHandle, pasta: String, caminho: Option<String>, linha: Option<u32>) -> Result<String, String> {
    blocking(move || painel::acoes::open_vscode(&painel_ctx(&app).0, &pasta, caminho.as_deref(), linha)).await
}

#[tauri::command]
async fn painel_open_folder(app: AppHandle, pasta: String) -> Result<(), String> {
    blocking(move || painel::acoes::open_folder(&painel_ctx(&app).0, &pasta)).await
}

/// VS Code encontrado (caminho do code.cmd), para a interface avisar quando falta.
#[tauri::command]
fn painel_vscode() -> Option<String> {
    painel::acoes::find_code_cmd().map(|p| p.display().to_string())
}

/* Integração com IA, nível 1 (só no app). */

/// CLIs de IA detectadas (cache; `forcar` = "Detectar novamente").
#[tauri::command]
async fn painel_ia_clis(app: AppHandle, forcar: bool) -> Result<painel::ia::Deteccao, String> {
    blocking(move || Ok(painel::ia::clis(&painel_ctx(&app).0, &Layout::system(), forcar))).await
}

/// Grava as CLIs personalizadas (Configurações) e detecta de novo.
#[tauri::command]
async fn painel_ia_save_custom(app: AppHandle, lista: Vec<config::CliPersonalizada>) -> Result<painel::ia::Deteccao, String> {
    blocking(move || {
        for p in &lista {
            painel::ia::valida_personalizada(p)?;
        }
        let cfg = {
            let state = app.state::<AppState>();
            let mut cfg = state.config.lock().unwrap();
            cfg.ia_personalizadas = lista;
            cfg.save()?;
            cfg.clone()
        };
        Ok(painel::ia::detectar(&cfg, &Layout::system()))
    })
    .await
}

/// "Abrir com IA": a CLI (ou só o terminal, `cli_id = "terminal"`) na pasta do projeto.
#[tauri::command]
async fn painel_ia_open_terminal(app: AppHandle, pasta: String, cli_id: String, continuar: bool) -> Result<String, String> {
    blocking(move || painel::ia::abrir_terminal(&painel_ctx(&app).0, &Layout::system(), &pasta, &cli_id, continuar)).await
}

/* ---------- IA nível 2: motor (a tela é da Etapa 11) ---------- */

/// Avisos das execuções: selo "IA trabalhando…" (evento `painel-ia`), toast e,
/// com a janela escondida, o texto da bandeja.
fn ia_avisar(app: &AppHandle) -> painel::ia_run::Avisar {
    let app = app.clone();
    std::sync::Arc::new(move |a: painel::ia_run::Aviso| {
        use painel::ia_run::Aviso;
        match a {
            Aviso::Mudou => {
                let _ = app.emit("painel-ia", painel::ia_run::ativas());
            }
            Aviso::QuaseTempo { pasta } => toast(&app, &[format!("A IA em {pasta} chegou perto do tempo-limite: será encerrada em 1 minuto.")]),
            Aviso::Terminou { pasta, status, arquivos } => {
                std::thread::spawn(painel::orquestrador::avancar_todas);
                let msg = match status.as_str() {
                    "ok" => format!("IA terminou em {pasta}: {arquivos} arquivo(s) alterado(s)."),
                    "parado" => format!("IA parada em {pasta}."),
                    "tempo" => format!("IA encerrada em {pasta}: passou do tempo-limite."),
                    _ => format!("IA terminou com erro em {pasta}."),
                };
                notificar(&app, &msg);
                toast(&app, &[msg]);
            }
            Aviso::Feature { texto } => {
                notificar(&app, &texto);
                toast(&app, &[texto]);
            }
        }
    })
}

/// Notificação do Windows quando a janela não está à vista (escondida na
/// bandeja, minimizada ou atrás de outra janela); o texto da bandeja também muda.
fn notificar(app: &AppHandle, msg: &str) {
    use tauri_plugin_notification::NotificationExt;
    let fora_de_vista = app
        .get_webview_window("main")
        .map(|w| !w.is_visible().unwrap_or(true) || w.is_minimized().unwrap_or(false) || !w.is_focused().unwrap_or(false))
        .unwrap_or(true);
    if fora_de_vista {
        tray::set_tooltip(app, &format!("JJPHPMY - {msg}"));
        if let Err(e) = app.notification().builder().title("JJPHPMY").body(msg).show() {
            eprintln!("[jjphpmy] notificação do Windows falhou: {e}");
        }
    }
}

/// Pasta do projeto validada pelo `resolver` (sem o prefixo \\?\).
fn ia_pasta(www: &std::path::Path, pasta: &str) -> Result<std::path::PathBuf, String> {
    let dir = painel::resolver(www, pasta, "")?;
    Ok(painel::caminho_normal(&dir))
}

/// Roda a CLI em segundo plano (orientação pelo stdin) e liga o `canal` à saída.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn painel_ia_run(
    app: AppHandle,
    pasta: String,
    cli_id: String,
    modo: String,
    orientacao: String,
    continuar: bool,
    confirmado: bool,
    modelo: Option<String>,
    canal: tauri::ipc::Channel<Vec<painel::ia_run::Evento>>,
) -> Result<String, String> {
    blocking(move || {
        let (cfg, www) = painel_ctx(&app);
        let layout = Layout::system();
        let dir = ia_pasta(&www, &pasta)?;
        let modo = painel::ia_run::Modo::parse(&modo)?;
        let d = painel::ia::clis(&cfg, &layout, false);
        let cli = d.clis.iter().find(|c| c.id == cli_id).ok_or_else(|| format!("CLI desconhecida: {cli_id}"))?;
        let exe = cli.caminho.clone().filter(|_| cli.instalada).ok_or_else(|| format!("{} não encontrado. Clique em \"Detectar novamente\" em Configurações.", cli.nome))?;
        let pedido = painel::ia_run::Pedido {
            pasta,
            dir,
            cli: cli.id.clone(),
            cli_nome: cli.nome.clone(),
            versao: cli.versao.clone(),
            exe: exe.into(),
            modo,
            orientacao,
            continuar,
            git: painel::git::find(&cfg),
            env: services::child_env(&cfg, &layout),
            max_execucoes: cfg.settings.ia_max_execucoes as usize,
            timeout: std::time::Duration::from_secs(u64::from(cfg.settings.ia_timeout_min.max(1)) * 60),
            extras: vec![],
            modelo,
        };
        let id = painel::ia_run::iniciar(&cfg, &layout, pedido, confirmado, ia_avisar(&app))?;
        painel::ia_run::anexar(&id, Box::new(move |ev| canal.send(ev).is_ok()))?;
        Ok(id)
    })
    .await
}

/// Liga a tela a uma execução (em andamento ou a última terminada): recebe tudo
/// o que já saiu. Devolve se ainda está rodando.
#[tauri::command]
fn painel_ia_attach(run_id: String, canal: tauri::ipc::Channel<Vec<painel::ia_run::Evento>>) -> Result<bool, String> {
    painel::ia_run::anexar(&run_id, Box::new(move |ev| canal.send(ev).is_ok()))
}

#[tauri::command]
fn painel_ia_stop(run_id: String) -> Result<(), String> {
    painel::ia_run::parar(&run_id)
}

/// Ollama: estado (instalado, rodando, porta, modelo escolhido).
#[tauri::command]
async fn ollama_estado(app: AppHandle) -> serde_json::Value {
    let (cfg, _) = painel_ctx(&app);
    // Fora da thread da janela: a checagem do serviço pode levar até 2 s.
    let rodando = blocking({
        let cfg = cfg.clone();
        move || Ok(ollama::rodando(&cfg))
    })
    .await
    .unwrap_or(false);
    serde_json::json!({
        "instalado": ollama::instalado(&cfg).is_some(),
        "rodando": rodando,
        "baixando": ollama::baixando_agora(),
        "porta": ollama::porta(&cfg),
        "modelo": cfg.settings.ollama_modelo,
        "contexto": services::OLLAMA_CONTEXTO,
    })
}

#[tauri::command]
async fn ollama_modelos(app: AppHandle) -> Result<Vec<ollama::Modelo>, String> {
    let (cfg, _) = painel_ctx(&app);
    ollama::listar(&cfg).await
}

/// Baixa um modelo; o progresso vai pelo `canal`.
#[tauri::command]
async fn ollama_baixar(app: AppHandle, nome: String, canal: tauri::ipc::Channel<ollama::Progresso>) -> Result<(), String> {
    let (cfg, _) = painel_ctx(&app);
    ollama::baixar(&cfg, nome.trim(), |p| {
        let _ = canal.send(p);
    })
    .await
}

#[tauri::command]
fn ollama_cancelar() {
    ollama::cancelar();
}

#[tauri::command]
async fn ollama_remover(app: AppHandle, nome: String) -> Result<(), String> {
    let (cfg, _) = painel_ctx(&app);
    ollama::remover(&cfg, &nome).await
}

#[tauri::command]
fn painel_ia_ativas() -> Vec<painel::ia_run::Ativa> {
    painel::ia_run::ativas()
}

/// Texto da confirmação que a tela deve pedir antes de enviar (ou nada).
#[tauri::command]
fn painel_ia_confirmacao(app: AppHandle, pasta: String, modo: String) -> Result<Option<String>, String> {
    let (cfg, www) = painel_ctx(&app);
    let dir = ia_pasta(&www, &pasta)?;
    let tem_git = painel::git::find(&cfg).is_some() && dir.join(".git").exists();
    Ok(painel::ia_run::precisa_confirmar(painel::ia_run::Modo::parse(&modo)?, tem_git).map(String::from))
}

#[tauri::command]
fn painel_ia_historico(pasta: String) -> Result<Vec<painel::ia_run::Registro>, String> {
    painel::valid_folder(&pasta)?;
    let mut h = painel::ia_run::historico(&Layout::system(), &pasta);
    h.reverse();
    Ok(h)
}

/// Saída de uma execução passada, refeita a partir do log.
#[tauri::command]
async fn painel_ia_eventos(app: AppHandle, pasta: String, run_id: String) -> Result<Vec<painel::ia_run::Evento>, String> {
    blocking(move || {
        let (_, www) = painel_ctx(&app);
        let dir = ia_pasta(&www, &pasta)?;
        painel::ia_run::eventos_do_log(&Layout::system(), &pasta, &run_id, &dir)
    })
    .await
}

/// (pasta, git, árvores antes e depois) de uma execução com ponto de restauração.
fn ia_arvores(app: &AppHandle, pasta: &str, run_id: &str) -> Result<(std::path::PathBuf, std::path::PathBuf, String, String), String> {
    let (cfg, www) = painel_ctx(app);
    let dir = ia_pasta(&www, pasta)?;
    let reg = painel::ia_run::registro(&Layout::system(), pasta, run_id)?;
    let (Some(antes), Some(depois)) = (reg.antes.clone(), reg.depois) else {
        return Err(if reg.antes.is_some() {
            "Não foi possível criar o ponto de restauração depois da execução: o Desfazer não está disponível.".into()
        } else {
            "Esta execução não tem ponto de restauração (modo só leitura ou projeto sem git).".into()
        });
    };
    let git = painel::git::find(&cfg).ok_or("Git não encontrado. Instale pela aba Pacotes.")?;
    Ok((dir, git, antes, depois))
}

#[tauri::command]
async fn painel_ia_diff(app: AppHandle, pasta: String, run_id: String, caminho: String, revelar: bool) -> Result<painel::git::Diff, String> {
    blocking(move || {
        let (dir, git, antes, depois) = ia_arvores(&app, &pasta, &run_id)?;
        painel::ia_run::diff(&git, &dir, &antes, &depois, &caminho, revelar)
    })
    .await
}

/* ---------- Deep link jjphpmy:// ---------- */

/// Link aceito (`painel::link::parse`) e pasta existente em www: mostra a janela
/// no Painel e pede à tela para abrir o projeto. Nunca envia nem roda nada.
fn abrir_link(app: &AppHandle, url: &str) {
    let Some(destino) = painel::link::parse(url) else {
        eprintln!("[jjphpmy] link ignorado: {url}");
        return;
    };
    let (_, www) = painel_ctx(app);
    if painel::resolver(&www, &destino.pasta, "").is_err() {
        toast(app, &[format!("Projeto não encontrado: {}", destino.pasta)]);
        return;
    }
    *painel::link::pendente().lock().unwrap_or_else(|e| e.into_inner()) = Some(destino);
    tray::show_window(app, Some("painel"));
    let _ = app.emit("abrir-projeto", ());
}

/// Link que a tela ainda não abriu (busca ao carregar e quando chega o evento).
#[tauri::command]
fn deep_link_pendente() -> Option<painel::link::Destino> {
    painel::link::pendente().lock().unwrap_or_else(|e| e.into_inner()).take()
}

/* ---------- Orquestrador de IA (docs/orquestrador.md) ---------- */

/// Dá ao orquestrador o que ele precisa para rodar a CLI (lido a cada uso:
/// configurações e CLI detectada podem mudar com o app aberto).
fn orq_configurar(app: &AppHandle) {
    let app = app.clone();
    painel::orquestrador::configurar(std::sync::Arc::new(move |cli: &str| {
        let (cfg, www) = painel_ctx(&app);
        let layout = Layout::system();
        // cli vazia: contexto base (pastas, git e estado), sem exigir CLI instalada.
        let (exe, cli_nome, versao) = if cli.is_empty() {
            (std::path::PathBuf::new(), String::new(), None)
        } else {
            let d = painel::ia::clis(&cfg, &layout, false);
            let info = d.clis.iter().find(|c| c.id == cli && c.instalada).ok_or_else(|| format!("{cli} não está instalado. Instale pela aba Pacotes."))?;
            (std::path::PathBuf::from(info.caminho.clone().unwrap_or_default()), info.nome.clone(), info.versao.clone())
        };
        let git = painel::git::find(&cfg).ok_or("Git não encontrado. Instale pela aba Pacotes.")?;
        let h = app.clone();
        Ok(painel::orquestrador::Contexto {
            env: services::child_env(&cfg, &layout),
            cfg,
            layout,
            www,
            git,
            exe,
            cli_nome,
            versao,
            avisar: ia_avisar(&app),
            mudou: std::sync::Arc::new(move || {
                let _ = h.emit("orquestrador", ());
            }),
        })
    }));
}

#[tauri::command]
fn orq_lista() -> Vec<painel::orquestrador::Feature> {
    painel::orquestrador::lista(&Layout::system())
}

#[tauri::command]
async fn orq_criar(nova: painel::orquestrador::NovaFeature) -> Result<painel::orquestrador::Feature, String> {
    blocking(move || painel::orquestrador::criar(nova)).await
}

#[tauri::command]
async fn orq_aprovar(id: String, confirmado: bool) -> Result<(), String> {
    blocking(move || painel::orquestrador::aprovar(&id, confirmado)).await
}

#[tauri::command]
async fn orq_custo_max(id: String, valor: Option<f64>) -> Result<(), String> {
    blocking(move || painel::orquestrador::definir_custo_max(&id, valor)).await
}

#[tauri::command]
async fn orq_refazer(id: String, pasta: String, observacao: String) -> Result<(), String> {
    blocking(move || painel::orquestrador::refazer(&id, &pasta, &observacao)).await
}

#[tauri::command]
async fn orq_corrigir(id: String, pasta: String, observacao: String) -> Result<(), String> {
    blocking(move || painel::orquestrador::corrigir(&id, &pasta, &observacao)).await
}

#[tauri::command]
async fn orq_pausar(id: String) -> Result<(), String> {
    blocking(move || painel::orquestrador::pausar(&id)).await
}

#[tauri::command]
async fn orq_retomar(id: String) -> Result<(), String> {
    blocking(move || painel::orquestrador::retomar(&id)).await
}

#[tauri::command]
async fn orq_cancelar(id: String) -> Result<(), String> {
    blocking(move || painel::orquestrador::cancelar(&id)).await
}

#[tauri::command]
async fn orq_alteracoes(id: String, pasta: String) -> Result<Vec<painel::git::Mudanca>, String> {
    blocking(move || painel::orquestrador::alteracoes_projeto(&id, &pasta)).await
}

#[tauri::command]
async fn orq_diff(id: String, pasta: String, caminho: String, revelar: bool) -> Result<painel::git::Diff, String> {
    blocking(move || painel::orquestrador::diff_projeto(&id, &pasta, &caminho, revelar)).await
}

/// Mensagem de commit proposta para um projeto da feature.
#[tauri::command]
fn orq_mensagem(id: String, pasta: String) -> Result<String, String> {
    let f = painel::orquestrador::carregar(&Layout::system(), &id)?;
    let p = f.projetos.iter().find(|p| p.pasta == pasta).ok_or("Projeto não está na feature.")?;
    Ok(painel::orquestrador::mensagem_proposta(&f, p))
}

/// Commit aprovado pelo usuário (e push, se `push`).
#[tauri::command]
async fn orq_commit(id: String, pasta: String, mensagem: String, push: bool) -> Result<String, String> {
    blocking(move || {
        let hash = painel::orquestrador::commit(&id, &pasta, &mensagem)?;
        if push {
            let r = painel::orquestrador::push(&id, &pasta)?;
            return Ok(format!("Commit {} e {}", &hash[..hash.len().min(8)], r.to_lowercase()));
        }
        Ok(format!("Commit {} feito.", &hash[..hash.len().min(8)]))
    })
    .await
}

#[tauri::command]
async fn orq_push(id: String, pasta: String) -> Result<String, String> {
    blocking(move || painel::orquestrador::push(&id, &pasta)).await
}

/// Execuções recentes de todos os projetos (Monitor de IA).
#[tauri::command]
fn painel_ia_recentes(limite: u32) -> Vec<painel::ia_run::Registro> {
    painel::ia_run::recentes(&Layout::system(), limite.clamp(1, 500) as usize)
}

#[tauri::command]
fn painel_ia_modelos() -> Vec<painel::ia_run::Modelo> {
    painel::ia_run::modelos_salvos(&Layout::system())
}

#[tauri::command]
fn painel_ia_save_modelos(lista: Vec<painel::ia_run::Modelo>) -> Result<Vec<painel::ia_run::Modelo>, String> {
    let layout = Layout::system();
    painel::ia_run::salvar_modelos(&layout, &lista)?;
    Ok(painel::ia_run::modelos_salvos(&layout))
}

/// Alterações não commitadas do projeto (lista ao vivo do Monitor de IA).
#[tauri::command]
async fn painel_alteracoes(app: AppHandle, pasta: String) -> Result<Vec<painel::git::Mudanca>, String> {
    blocking(move || {
        let (cfg, www) = painel_ctx(&app);
        let dir = ia_pasta(&www, &pasta)?;
        let git = painel::git::find(&cfg).ok_or("Git não encontrado. Instale pela aba Pacotes.")?;
        painel::git::alteracoes(&git, &dir)
    })
    .await
}

#[tauri::command]
async fn painel_alteracao_diff(app: AppHandle, pasta: String, caminho: String, revelar: bool) -> Result<painel::git::Diff, String> {
    blocking(move || {
        let (cfg, www) = painel_ctx(&app);
        let dir = ia_pasta(&www, &pasta)?;
        let git = painel::git::find(&cfg).ok_or("Git não encontrado. Instale pela aba Pacotes.")?;
        painel::git::alteracao_diff(&git, &www, &pasta, &dir, &caminho, revelar)
    })
    .await
}

/// Desfaz o que a IA mudou (tudo ou os caminhos escolhidos). Nunca faz commit.
#[tauri::command]
async fn painel_ia_desfazer(app: AppHandle, pasta: String, run_id: String, caminhos: Option<Vec<String>>) -> Result<Vec<String>, String> {
    blocking(move || {
        if painel::ia_run::ocupada(&pasta) {
            return Err("Há uma IA trabalhando neste projeto. Pare a execução antes de desfazer.".into());
        }
        let (dir, git, antes, depois) = ia_arvores(&app, &pasta, &run_id)?;
        let feitos = painel::ia_run::desfazer(&git, &dir, &antes, &depois, caminhos.as_deref())?;
        let _ = app.emit("projects-changed", ());
        Ok(feitos)
    })
    .await
}

#[tauri::command]
async fn painel_find(app: AppHandle, pasta: String, termo: String) -> Result<Vec<String>, String> {
    blocking(move || painel::files::find(&painel_ctx(&app).1, &pasta, &termo)).await
}

#[tauri::command]
async fn painel_file(app: AppHandle, pasta: String, caminho: String, revelar: bool) -> Result<painel::files::Arquivo, String> {
    blocking(move || {
        let (_, www) = painel_ctx(&app);
        painel::files::file(&www, &pasta, &caminho, revelar)
    })
    .await
}

/* ---------- Compartilhar site (Cloudflare Tunnel) ---------- */

/// Abre um link público temporário para o site (`host` = "loja.test").
#[tauri::command]
async fn share_site(app: AppHandle, host: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let cfg = state.config.lock().unwrap().clone();
        // O túnel aponta para o servidor web que estiver rodando.
        let server = ["apache", "nginx"]
            .into_iter()
            .find(|s| state.services.is_running(s))
            .ok_or("Inicie o Apache ou o Nginx em Serviços e Portas antes de compartilhar.")?;
        let port = cfg.service(server).map(|s| s.port).unwrap_or(80);
        let url = state.tunnels.share(&cfg, &host, port)?;
        let _ = app.emit("sites-changed", ());
        Ok(url)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn stop_share(app: AppHandle, state: State<AppState>, host: String) {
    state.tunnels.stop(&host);
    let _ = app.emit("sites-changed", ());
}

/// Links ativos: host -> URL pública.
#[tauri::command]
fn shared_sites(state: State<AppState>) -> std::collections::HashMap<String, String> {
    state.tunnels.list()
}

/* ---------- Novo projeto ---------- */

#[tauri::command]
fn project_templates() -> Vec<projects::Template> {
    projects::TEMPLATES.to_vec()
}

/// Cria um projeto em www a partir de um modelo (evento `project-log` com a saída).
#[tauri::command]
async fn create_project(app: AppHandle, template: String, name: String) -> Result<String, String> {
    static BUSY: AtomicBool = AtomicBool::new(false);
    if BUSY.swap(true, Ordering::SeqCst) {
        return Err("Já existe um projeto sendo criado.".into());
    }
    let result = tauri::async_runtime::spawn_blocking(move || {
        let cfg = app.state::<AppState>().config.lock().unwrap().clone();
        let log = |msg: String| {
            let _ = app.emit("project-log", msg);
        };
        projects::create(&cfg, &layout(), &template, name.trim(), &log)
    })
    .await
    .map_err(|e| e.to_string());
    BUSY.store(false, Ordering::SeqCst);
    result?
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct BackupFile {
    name: String,
    size_kb: u64,
}

#[tauri::command]
fn backup_list() -> Vec<BackupFile> {
    backup::list(&layout())
        .into_iter()
        .map(|p| BackupFile {
            name: p.file_name().unwrap_or_default().to_string_lossy().to_string(),
            size_kb: std::fs::metadata(&p).map(|m| m.len() / 1024).unwrap_or(0),
        })
        .collect()
}

#[tauri::command]
async fn backup_restore(app: AppHandle, name: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let cfg = state.config.lock().unwrap().clone();
        backup::restore(&cfg, &layout(), &name, &state.services.running_ids()).map(|r| r.join("\n"))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn list_sites(state: State<AppState>) -> Vec<vhosts::Site> {
    let cfg = state.config.lock().unwrap().clone();
    vhosts::sites(&cfg)
}

/// Cria os dados dos bancos ativos que ainda não têm (MySQL, PostgreSQL...).
/// Demora alguns segundos: rode fora da thread da interface.
fn init_databases(app: &AppHandle, state: &AppState) {
    let cfg = state.config.lock().unwrap().clone();
    match confgen::init_data(&cfg, &Layout::system()) {
        Ok(done) if !done.is_empty() => toast(app, &[format!("Banco de dados criado: {}.", done.join(", "))]),
        Ok(_) => {}
        Err(e) => toast(app, &[e]),
    }
}

#[tauri::command]
fn get_config(state: State<AppState>) -> Config {
    state.config.lock().unwrap().clone()
}

#[tauri::command]
fn save_settings(app: AppHandle, state: State<AppState>, mut settings: Settings) -> Result<(), String> {
    // Limites da IA (Configurações → Integração com IA).
    settings.ia_max_execucoes = settings.ia_max_execucoes.clamp(1, 10);
    settings.ia_timeout_min = settings.ia_timeout_min.clamp(1, 600);
    settings.ollama_modelo = settings.ollama_modelo.trim().to_string();
    if !settings.ollama_modelo.is_empty() && !ollama::valid_modelo(&settings.ollama_modelo) {
        return Err(format!("Nome de modelo do Ollama inválido: {}", settings.ollama_modelo));
    }
    let autolaunch = app.autolaunch();
    if autolaunch.is_enabled().unwrap_or(false) != settings.start_with_windows {
        let res = if settings.start_with_windows { autolaunch.enable() } else { autolaunch.disable() };
        res.map_err(|e| format!("Falha ao configurar a inicialização com o Windows: {e}"))?;
    }
    {
        let mut cfg = state.config.lock().unwrap();
        cfg.settings = settings;
        cfg.save()?;
    }
    refresh(&app, &state);
    watch_www(&app);
    painel_scan_bg(&app, painel::scanner::Forcar::Nada);
    Ok(())
}

#[tauri::command]
fn save_services(app: AppHandle, state: State<AppState>, services: Vec<ServiceEntry>) -> Result<(), String> {
    let conflicts = config::port_conflicts(&services);
    if !conflicts.is_empty() {
        return Err(conflicts.join("\n"));
    }
    {
        let mut cfg = state.config.lock().unwrap();
        cfg.services = services;
        cfg.save()?;
    }
    refresh(&app, &state);
    restart_hint(&app, &state, services::ORDER);
    Ok(())
}

/// Botão "Recriar arquivos de configuração": regrava tudo, inclusive os
/// arquivos editados pelo usuário.
#[tauri::command]
fn regenerate_configs(state: State<AppState>) -> Result<confgen::Report, String> {
    let cfg = {
        let mut cfg = state.config.lock().unwrap();
        if confgen::ensure_secret(&mut cfg) {
            cfg.save()?;
        }
        cfg.clone()
    };
    confgen::generate(&cfg, &Layout::system(), true)
}

#[tauri::command]
fn get_catalog(state: State<AppState>) -> Catalog {
    state.catalog.clone()
}

/// Versões disponíveis de um pacote (cache de 24 h; `force` busca de novo).
#[tauri::command]
async fn fetch_versions(
    state: State<'_, AppState>,
    id: String,
    force: Option<bool>,
) -> Result<versions::VersionList, String> {
    let pkg = state.catalog.get(&id).cloned().ok_or_else(|| format!("Pacote desconhecido: '{id}'"))?;
    let list = versions::versions_for(&pkg, force.unwrap_or(false)).await;
    if let Some(e) = &list.error {
        eprintln!("[jjphpmy] versões de {id}: {e}");
    }
    Ok(list)
}

#[tauri::command]
fn resolve_selection(state: State<AppState>, selected: Vec<String>) -> Result<deps::Resolution, String> {
    deps::resolve(&state.catalog, &selected)
}

#[derive(Debug, Deserialize)]
struct InstallRequest {
    id: String,
    /// `None` = versão mais recente.
    version: Option<String>,
}

/// Impede duas instalações ao mesmo tempo (clique duplo, por exemplo).
static INSTALLING: AtomicBool = AtomicBool::new(false);

struct InstallGuard;
impl Drop for InstallGuard {
    fn drop(&mut self) {
        INSTALLING.store(false, Ordering::SeqCst);
    }
}

/// Registra o pacote instalado; vira a versão ativa se não houver outra.
fn register(state: &AppState, pkg: InstalledPackage) -> Result<(), String> {
    let mut cfg = state.config.lock().unwrap();
    cfg.installed.retain(|p| !p.same(&pkg.id, &pkg.version, pkg.variant.as_deref()));
    let has_active = cfg.installed.iter().any(|p| p.id == pkg.id && p.variant == pkg.variant && p.active);
    // Notepad++ instalado vira o editor do menu "Editar configuração" (se ainda era o Bloco de Notas).
    if pkg.id == "notepadpp" && cfg.settings.editor.eq_ignore_ascii_case("notepad.exe") {
        cfg.settings.editor = std::path::Path::new(&pkg.path).join("notepad++.exe").display().to_string();
    }
    // Pacote novo com serviço: já vem marcado como "Ativado" para o "Iniciar tudo".
    if let Some(svc) = cfg.services.iter_mut().find(|s| s.id == pkg.id) {
        svc.enabled = true;
    }
    cfg.installed.push(InstalledPackage { active: !has_active, ..pkg });
    cfg.save()
}

/// Instala na ordem de `install_order`, emitindo `install-progress`.
/// Para no primeiro erro, porque os pacotes seguintes podem depender dele.
#[tauri::command]
async fn install_packages(
    app: AppHandle,
    state: State<'_, AppState>,
    packages: Vec<InstallRequest>,
) -> Result<Config, String> {
    if INSTALLING.swap(true, Ordering::SeqCst) {
        return Err("Já existe uma instalação em andamento.".into());
    }
    let _guard = InstallGuard;

    let ids: Vec<String> = packages.iter().map(|p| p.id.clone()).collect();
    let plan = deps::resolve(&state.catalog, &ids)?;
    let chosen = |id: &str| plan.install_order.iter().any(|x| x == id);

    for id in &plan.install_order {
        let pkg = state.catalog.get(id).cloned().ok_or_else(|| format!("Pacote desconhecido: '{id}'"))?;
        let version = packages.iter().find(|p| &p.id == id).and_then(|p| p.version.clone());
        // PHP: TS para o Apache, NTS para o Nginx (as duas se houver os dois).
        let variants: Vec<Option<&str>> = if id == "php" {
            let mut v = Vec::new();
            if chosen("apache") || !chosen("nginx") {
                v.push(Some("ts"));
            }
            if chosen("nginx") {
                v.push(Some("nts"));
            }
            v
        } else {
            vec![None]
        };
        for variant in variants {
            let already = version.as_ref().is_some_and(|v| {
                let cfg = state.config.lock().unwrap();
                cfg.installed.iter().any(|p| p.same(id, v, variant))
                    && installer::install_dir(id, v, variant).exists()
            });
            if already {
                let _ = app.emit(
                    "install-progress",
                    installer::Progress {
                        id: id.clone(),
                        version: version.clone().unwrap_or_default(),
                        stage: "skipped".into(),
                        received: 0,
                        total: None,
                        message: Some("Esta versão já está instalada.".into()),
                    },
                );
                continue;
            }
            match installer::install(&app, &pkg, version.clone(), variant).await {
                Ok(Some(installed)) => register(&state, installed)?,
                Ok(None) if pkg.source.kind == "manual" => {
                    use tauri_plugin_opener::OpenerExt;
                    if let Err(e) = app.opener().open_url(pkg.source.url.clone(), None::<&str>) {
                        toast(&app, &[format!("Não foi possível abrir o navegador ({e}). Abra você: {}", pkg.source.url)]);
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    let _ = app.emit(
                        "install-progress",
                        installer::Progress {
                            id: id.clone(),
                            version: version.clone().unwrap_or_default(),
                            stage: "error".into(),
                            received: 0,
                            total: None,
                            message: Some(e.clone()),
                        },
                    );
                    refresh(&app, &state);
                    return Err(e);
                }
            }
        }
    }
    refresh(&app, &state);

    // Bancos novos: cria a pasta de dados (o MySQL leva alguns segundos).
    for id in plan.install_order.iter().filter(|id| ["mysql", "mariadb", "postgresql", "mongodb", "redis", "opensearch", "elasticsearch"].contains(&id.as_str())) {
        let _ = app.emit(
            "install-progress",
            installer::Progress {
                id: id.clone(),
                version: String::new(),
                stage: "extract".into(),
                received: 0,
                total: None,
                message: Some("Criando o banco de dados...".into()),
            },
        );
    }
    let (app2, cfg) = (app.clone(), state.config.lock().unwrap().clone());
    let result = tauri::async_runtime::spawn_blocking(move || confgen::init_data(&cfg, &Layout::system()))
        .await
        .map_err(|e| e.to_string())?;
    for id in plan.install_order.iter().filter(|id| ["mysql", "mariadb", "postgresql", "mongodb", "redis", "opensearch", "elasticsearch"].contains(&id.as_str())) {
        let (stage, message) = match &result {
            Ok(_) => ("done", "Pronto. Banco de dados criado.".to_string()),
            Err(e) => ("error", e.clone()),
        };
        let _ = app2.emit(
            "install-progress",
            installer::Progress {
                id: id.clone(),
                version: String::new(),
                stage: stage.into(),
                received: 0,
                total: None,
                message: Some(message),
            },
        );
    }
    result?;
    Ok(state.config.lock().unwrap().clone())
}

/// Aba "Instalados": torna esta a versão ativa do pacote (e variante).
#[tauri::command]
fn set_active_version(
    app: AppHandle,
    state: State<AppState>,
    id: String,
    version: String,
    variant: Option<String>,
) -> Result<Config, String> {
    {
        let mut cfg = state.config.lock().unwrap();
        if !cfg.installed.iter().any(|p| p.same(&id, &version, variant.as_deref())) {
            return Err(format!("{id} {version} não está instalado."));
        }
        for p in cfg.installed.iter_mut().filter(|p| p.id == id && p.variant == variant) {
            p.active = p.version == version;
        }
        cfg.save()?;
    }
    refresh(&app, &state);
    // Outra versão maior do banco usa outra pasta de dados, que pode não existir.
    let handle = app.clone();
    std::thread::spawn(move || init_databases(&handle, &handle.state::<AppState>()));
    let affected = if id == "php" { vec!["apache", "nginx"] } else { vec![id.as_str()] };
    restart_hint(&app, &state, &affected);
    Ok(state.config.lock().unwrap().clone())
}

/// Avisa que serviços rodando só usam a mudança depois de reiniciar.
fn restart_hint(app: &AppHandle, state: &AppState, ids: &[&str]) {
    let names: Vec<&str> =
        ids.iter().filter(|id| state.services.is_running(id)).map(|id| services::display_name(id)).collect();
    if !names.is_empty() {
        toast(app, &[format!("Reinicie {} para aplicar a mudança.", names.join(", "))]);
    }
}

/// Aba "Instalados": apaga a pasta da versão e tira do registro.
#[tauri::command]
fn remove_installed(
    app: AppHandle,
    state: State<AppState>,
    id: String,
    version: String,
    variant: Option<String>,
) -> Result<Config, String> {
    {
        let mut cfg = state.config.lock().unwrap();
        let Some(pos) = cfg.installed.iter().position(|p| p.same(&id, &version, variant.as_deref())) else {
            return Err(format!("{id} {version} não está instalado."));
        };
        let service = if id == "php" { if variant.as_deref() == Some("nts") { "php-cgi" } else { "apache" } } else { id.as_str() };
        if cfg.installed[pos].active && state.services.is_running(service) {
            return Err(format!(
                "{} está rodando com esta versão. Pare o serviço antes de remover.",
                services::display_name(service)
            ));
        }
        installer::remove(&cfg.installed[pos])?;
        let removed = cfg.installed.remove(pos);
        if removed.active {
            if let Some(next) = cfg.installed.iter_mut().find(|p| p.id == id && p.variant == variant) {
                next.active = true;
            }
        }
        cfg.save()?;
    }
    refresh(&app, &state);
    Ok(state.config.lock().unwrap().clone())
}

/* ---------- Serviços (Etapa 5) ---------- */

/// Avisa a interface e atualiza o tooltip da bandeja.
fn services_changed(app: &AppHandle) {
    let running = app.state::<AppState>().services.running_ids();
    let names: Vec<&str> = running.iter().filter(|id| *id != "php-cgi").map(|id| services::display_name(id)).collect();
    let tooltip = if names.is_empty() { "JJPHPMY - nenhum serviço rodando".to_string() } else { format!("JJPHPMY - {}", names.join(", ")) };
    tray::set_tooltip(app, &tooltip);
    let _ = app.emit("services-changed", ());
}

fn layout() -> Layout {
    Layout::system()
}

/// Inicia os serviços instalados e marcados como "Ativado". Continua mesmo se
/// um falhar; devolve os erros.
pub fn start_all(app: &AppHandle) -> Vec<String> {
    let state = app.state::<AppState>();
    let cfg = state.config.lock().unwrap().clone();
    let ids: Vec<&str> = services::ORDER
        .iter()
        .copied()
        .filter(|id| cfg.service(id).is_some_and(|s| s.enabled) && cfg.installed.iter().any(|p| p.id == *id && p.active))
        .collect();
    if ids.is_empty() {
        return vec!["Nenhum serviço instalado e ativado. Instale na aba Pacotes e marque \"Ativado\" em Serviços e Portas.".into()];
    }
    let mut errors = Vec::new();
    for id in ids {
        if let Err(e) = state.services.start(&cfg, &layout(), id) {
            errors.push(e);
        }
        services_changed(app);
    }
    errors
}

/// Para tudo na ordem inversa (servidores web antes dos bancos).
pub fn stop_all(app: &AppHandle) {
    let state = app.state::<AppState>();
    for id in state.services.running_ids().iter().rev() {
        state.services.stop(id);
    }
    services_changed(app);
}

#[tauri::command]
fn services_status(state: State<AppState>) -> Vec<services::Status> {
    let cfg = state.config.lock().unwrap().clone();
    state.services.status(&cfg)
}

/// Iniciar, parar ou reiniciar um serviço (fora da thread da interface).
#[tauri::command]
async fn service_action(app: AppHandle, id: String, action: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let cfg = state.config.lock().unwrap().clone();
        let result = match action.as_str() {
            "start" => state.services.start(&cfg, &layout(), &id),
            "stop" => {
                state.services.stop(&id);
                Ok(())
            }
            "restart" => {
                state.services.stop(&id);
                state.services.start(&cfg, &layout(), &id)
            }
            other => Err(format!("Ação desconhecida: {other}")),
        };
        services_changed(&app);
        result
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn start_all_services(app: AppHandle) -> Result<(), String> {
    let errors = tauri::async_runtime::spawn_blocking(move || start_all(&app)).await.map_err(|e| e.to_string())?;
    if errors.is_empty() { Ok(()) } else { Err(errors.join("\n\n")) }
}

#[tauri::command]
async fn stop_all_services(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || stop_all(&app)).await.map_err(|e| e.to_string())
}

#[tauri::command]
fn open_terminal(state: State<AppState>) -> Result<(), String> {
    let cfg = state.config.lock().unwrap().clone();
    services::open_terminal(&cfg, &layout())
}

/* ---------- Atualização automática (Etapa 10) ---------- */

/// Procura uma versão nova no GitHub Releases (assinada). Com `install`,
/// para os serviços, instala e reinicia o JJPHPMY.
#[tauri::command]
async fn check_update(app: AppHandle, install: bool) -> Result<String, String> {
    use tauri_plugin_updater::UpdaterExt;
    let updater = app.updater().map_err(|e| e.to_string())?;
    let update = updater
        .check()
        .await
        .map_err(|e| format!("Não foi possível verificar atualizações: {e}"))?;
    let Some(update) = update else {
        return Ok("Nenhuma atualização disponível.".into());
    };
    if !install {
        return Ok(format!("A versão {} do JJPHPMY está disponível.", update.version));
    }
    // Instalar reinicia o app: uma IA no meio perderia o registro e o Desfazer.
    let ia = painel::ia_run::ativas().len();
    if ia > 0 {
        return Err(format!("Há {ia} execução(ões) de IA em andamento. Espere terminar (ou clique em Parar) e instale a atualização depois."));
    }
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || stop_all(&handle)).await.map_err(|e| e.to_string())?;
    update
        .download_and_install(|_, _| {}, || {})
        .await
        .map_err(|e| format!("Não foi possível instalar a atualização: {e}"))?;
    app.restart();
}

/// QR Code PIX da tela Sobre ("Contribua com o projeto").
#[tauri::command]
fn pix_qr(amount_cents: u32) -> Result<pix::PixQr, String> {
    pix::qr(amount_cents)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let config = Config::load();
    let start_hidden = config.settings.run_minimized || std::env::args().any(|a| a == "--minimized");

    tauri::Builder::default()
        // Deve ser o primeiro plugin: uma segunda execução só reabre a janela.
        // single-instance antes do deep-link: um link com o app aberto vai para a janela existente.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| tray::show_window(app, None)))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, Some(vec!["--minimized"])))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(AppState { config: Mutex::new(config), catalog: Catalog::embedded(), services: Default::default(), tunnels: Default::default(), watcher: Mutex::new(None) })
        .setup(move |app| {
            for dir in ["bin", "etc", "data", "www", "logs", "backup", "tmp", "config", "cache"] {
                let _ = std::fs::create_dir_all(base_path(&[dir]));
            }
            tray::create(app.handle())?;
            // Deep link jjphpmy:// (página web → app): só navega até o projeto.
            {
                use tauri_plugin_deep_link::DeepLinkExt;
                // No modo desenvolvimento registra o esquema (o instalador registra na versão instalada).
                #[cfg(all(debug_assertions, windows))]
                let _ = app.deep_link().register_all();
                let h = app.handle().clone();
                app.deep_link().on_open_url(move |e| {
                    for url in e.urls() {
                        abrir_link(&h, url.as_str());
                    }
                });
                if let Ok(Some(urls)) = app.deep_link().get_current() {
                    for url in urls {
                        abrir_link(app.handle(), url.as_str());
                    }
                }
            }
            // Orquestrador de IA: contexto para rodar as CLIs e features interrompidas ficam pausadas.
            orq_configurar(app.handle());
            // Pontos de restauração da IA fora do .git dos projetos (o git gc não os apaga).
            painel::ia_run::definir_objetos(Layout::system().dir(&["data", "painel", "ia", "objetos"]));
            painel::orquestrador::recuperar(&Layout::system());
            // Features rodando sem execução viva (esperando vaga) seguem sozinhas.
            std::thread::spawn(painel::orquestrador::avancar_todas);
            // Corrige arquivos e PATH se algo mudou com o app fechado (pasta apagada, por exemplo).
            // Depois, se "Iniciar tudo automaticamente" estiver ligado, inicia os serviços.
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                refresh(&handle, &handle.state::<AppState>());
                services_changed(&handle);
                // Painel de Projetos: atualiza o cache em segundo plano.
                painel_scan_bg(&handle, painel::scanner::Forcar::Nada);
                let settings = handle.state::<AppState>().config.lock().unwrap().settings.clone();
                // "Atualização automática": avisa quando há versão nova (instalar fica com o usuário,
                // porque a instalação para os serviços).
                if settings.auto_update {
                    let h = handle.clone();
                    tauri::async_runtime::spawn(async move {
                        if let Ok(msg) = check_update(h.clone(), false).await {
                            if msg.contains("disponível.") && !msg.starts_with("Nenhuma") {
                                toast(&h, &[format!("{msg} Use \"Verificar atualização agora\" na aba Sobre.")]);
                            }
                        }
                    });
                }
                let auto = settings.auto_start_all;
                if auto {
                    let errors = start_all(&handle);
                    toast(&handle, &errors);
                }
            });
            // Backup automático: confere a cada minuto se já passou o intervalo.
            // Só roda com algum banco ligado (sem banco, não há o que salvar).
            let handle = app.handle().clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_secs(60));
                let state = handle.state::<AppState>();
                let settings = state.config.lock().unwrap().settings.clone();
                let db_running = ["mysql", "mariadb", "postgresql", "mongodb"].iter().any(|id| state.services.is_running(id));
                if settings.auto_backup && db_running && backup::due(&layout(), settings.backup_interval_hours) {
                    match do_backup(&handle) {
                        Ok(r) if !r.skipped.is_empty() => toast(&handle, &[backup_message(&r)]),
                        Ok(_) => {}
                        Err(e) => toast(&handle, &[format!("Backup automático falhou: {e}")]),
                    }
                }
            });
            // Vigia: avisa quando um serviço para sozinho.
            let handle = app.handle().clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_secs(2));
                let state = handle.state::<AppState>();
                if state.services.reap() {
                    let cfg = state.config.lock().unwrap().clone();
                    let msgs: Vec<String> =
                        state.services.status(&cfg).into_iter().filter(|s| s.state == "error").filter_map(|s| s.message).collect();
                    toast(&handle, &msgs);
                    services_changed(&handle);
                }
            });
            watch_www(app.handle());
            if !start_hidden {
                tray::show_window(app.handle(), None);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Fechar a janela só esconde; para sair use "Sair" no menu da bandeja.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_config,
            save_settings,
            save_services,
            get_catalog,
            fetch_versions,
            resolve_selection,
            install_packages,
            set_active_version,
            remove_installed,
            regenerate_configs,
            services_status,
            service_action,
            start_all_services,
            stop_all_services,
            open_terminal,
            list_sites,
            backup_now,
            backup_info,
            backup_list,
            backup_restore,
            import_detect,
            import_run,
            project_templates,
            set_xdebug,
            php_extensions,
            save_php_extensions,
            set_site_php,
            share_site,
            stop_share,
            shared_sites,
            painel_overview,
            painel_rescan,
            painel_set_projeto,
            painel_project,
            painel_commits,
            painel_commit_files,
            painel_commit_diff,
            painel_tree,
            painel_file,
            painel_find,
            painel_stats,
            painel_ia_clis,
            painel_ia_save_custom,
            painel_ia_open_terminal,
            painel_ia_run,
            painel_ia_attach,
            painel_ia_stop,
            painel_ia_ativas,
            painel_ia_confirmacao,
            painel_ia_historico,
            painel_ia_eventos,
            painel_ia_diff,
            painel_ia_desfazer,
            painel_ia_recentes,
            painel_ia_modelos,
            painel_ia_save_modelos,
            ollama_estado,
            ollama_modelos,
            ollama_baixar,
            ollama_cancelar,
            ollama_remover,
            painel_alteracoes,
            painel_alteracao_diff,
            orq_lista,
            deep_link_pendente,
            orq_criar,
            orq_aprovar,
            orq_custo_max,
            orq_refazer,
            orq_corrigir,
            orq_pausar,
            orq_retomar,
            orq_cancelar,
            orq_alteracoes,
            orq_diff,
            orq_mensagem,
            orq_commit,
            orq_push,
            painel_open_vscode,
            painel_open_folder,
            painel_vscode,
            painel_compare,
            painel_families,
            painel_save_families,
            create_project,
            check_update,
            pix_qr,
        ])
        .run(tauri::generate_context!())
        .expect("erro ao iniciar o jjphpmy");
}
