//! Projetos semelhantes: cópias, forks e sistemas sobre o mesmo núcleo próprio
//! (por exemplo vários projetos com o mesmo `nucleo.php`), não só "dois Laravel".
//!
//! Cada projeto ganha uma impressão digital (`Digital`): o hash do conteúdo dos
//! arquivos de texto, os caminhos e os nomes das dependências. Ela fica em
//! `cache\painel\hashes.json` e é reaproveitada por (tamanho, mtime). Os pares
//! são pontuados com índices invertidos, sem comparar todos os conjuntos.

use crate::confgen::Layout;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Pastas que não entram na impressão digital: dependências, gerados e
/// bibliotecas de terceiros que costumam ser copiadas dentro dos projetos
/// (ligariam projetos sem relação entre si).
const SKIP_DIRS: [&str; 19] = [
    ".git", "vendor", "node_modules", "storage", "cache", "dist", "build", ".idea",
    "plugins", "phpmailer", "fonts", "webfonts", "mpdf", "tcpdf", "fpdf", "ckeditor", "tinymce", "font-awesome", "fontawesome",
];
/// Arquivos triviais/universais, que não diferenciam projetos.
const SKIP_FILES: [&str; 8] = [
    ".gitignore", ".editorconfig", ".gitattributes", "composer.lock", "package-lock.json", "yarn.lock", "pnpm-lock.yaml", ".ds_store",
];
const MIN_SIZE: u64 = 200;
const MAX_SIZE: u64 = 512 * 1024;
pub const MAX_FILES: usize = 20_000;
/// Arquivos idênticos (não triviais) que bastam para "Semelhante".
const MIN_IDENTICOS: usize = 15;
/// Nomes genéricos demais para dar nome a uma família.
const GENERICOS: [&str; 14] = [
    "index", "config", "readme", "composer", "package", "app", "main", "style", "styles", "functions", "global", "default", "home", "header",
];

/// Versão das regras da impressão digital: ao mudar o que entra ou sai
/// (pastas, arquivos ignorados), suba o número para tudo ser refeito.
pub const VERSAO: u32 = 3;

/// Impressão digital de um projeto.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Digital {
    pub versao: u32,
    /// caminho relativo -> (tamanho, mtime, hash de 16 hex; "" se não entra no hash).
    pub arquivos: BTreeMap<String, (u64, i64, String)>,
    /// Nomes das dependências do composer e do npm (sem versão).
    pub deps: Vec<String>,
    pub truncado: bool,
}

pub fn hashes_file(layout: &Layout) -> PathBuf {
    super::cache_dir(layout).join("hashes.json")
}

pub fn load_hashes(layout: &Layout) -> HashMap<String, Digital> {
    fs::read(hashes_file(layout)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Arquivos que não dizem nada sobre o projeto: licenças, travas de versão,
/// configurações genéricas de servidor e bibliotecas de terceiros copiadas
/// (jQuery, Bootstrap, arquivos minificados), que ligariam projetos sem relação.
fn skip_file(name: &str) -> bool {
    let n = name.to_lowercase();
    n.starts_with("license")
        || n.starts_with("licence")
        || n.starts_with("copying")
        || n.starts_with("copyright")
        || n.ends_with(".csv")
        || n.ends_with(".log")
        || SKIP_FILES.contains(&n.as_str())
        || [".htaccess", "web.config", "robots.txt", "favicon.ico"].contains(&n.as_str())
        || n.contains(".min.")
        || n.ends_with(".map")
        || n.ends_with(".download")
        || ((n.starts_with("jquery") || n.starts_with("bootstrap") || n.starts_with("popper")) && (n.ends_with(".js") || n.ends_with(".css")))
}

/// Extensões binárias: nem são abertas (imagens, fontes, documentos, compactados).
const BINARIOS: [&str; 34] = [
    "png", "jpg", "jpeg", "gif", "webp", "ico", "bmp", "tif", "tiff", "psd", "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx",
    "zip", "rar", "7z", "gz", "tgz", "woff", "woff2", "ttf", "otf", "eot", "mp3", "mp4", "avi", "mov", "exe", "dll", "apk",
];

/// Hash do conteúdo (CRLF vira LF); `None` se for binário.
fn hash_file(path: &Path) -> Option<String> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if BINARIOS.contains(&ext.as_str()) {
        return None;
    }
    let mut file = fs::File::open(path).ok()?;
    // Lê só o começo para decidir se é texto; o resto só se for.
    let mut bytes = Vec::with_capacity(8192);
    (&mut file).take(8000).read_to_end(&mut bytes).ok()?;
    if bytes.contains(&0) {
        return None;
    }
    file.take(MAX_SIZE).read_to_end(&mut bytes).ok()?;
    let mut h = Sha256::new();
    let mut last = 0;
    for (i, w) in bytes.windows(2).enumerate() {
        if w == b"\r\n" {
            h.update(&bytes[last..i]);
            last = i + 1;
        }
    }
    h.update(&bytes[last..]);
    Some(format!("{:x}", h.finalize())[..16].to_string())
}

fn dep_names(dir: &Path) -> Vec<String> {
    let mut out = BTreeSet::new();
    let read = |f: &str| fs::read(dir.join(f)).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
    for (file, keys) in [("composer.json", ["require", "require-dev"]), ("package.json", ["dependencies", "devDependencies"])] {
        if let Some(j) = read(file) {
            for k in keys {
                if let Some(o) = j[k].as_object() {
                    out.extend(o.keys().filter(|n| *n != "php" && !n.starts_with("ext-")).cloned());
                }
            }
        }
    }
    out.into_iter().collect()
}

/// Impressão digital da pasta. Reaproveita o hash de `prev` quando tamanho e mtime não mudaram.
pub fn fingerprint(dir: &Path, prev: Option<&Digital>) -> Digital {
    let mut d = Digital { versao: VERSAO, deps: dep_names(dir), ..Default::default() };
    let mut stack = vec![(dir.to_path_buf(), String::new())];
    'outer: while let Some((cur, rel)) = stack.pop() {
        for e in fs::read_dir(&cur).into_iter().flatten().flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            let caminho = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            if ft.is_dir() {
                let low = name.to_lowercase();
                // Pastas ocultas (.svn, .claude, .vscode...) são de ferramentas, não do projeto.
                if !low.starts_with('.') && !SKIP_DIRS.contains(&low.as_str()) && caminho.to_lowercase() != "public/build" {
                    stack.push((e.path(), caminho));
                }
                continue;
            }
            if skip_file(&name) {
                continue;
            }
            let Ok(meta) = e.metadata() else { continue };
            let (size, mtime) = (meta.len(), super::mtime(&meta));
            let hash = if (MIN_SIZE..=MAX_SIZE).contains(&size) {
                match prev.and_then(|p| p.arquivos.get(&caminho)).filter(|(s, m, _)| *s == size && *m == mtime) {
                    Some((_, _, h)) => h.clone(),
                    None => hash_file(&e.path()).unwrap_or_default(),
                }
            } else {
                String::new()
            };
            d.arquivos.insert(caminho, (size, mtime, hash));
            if d.arquivos.len() >= MAX_FILES {
                d.truncado = true;
                break 'outer;
            }
        }
    }
    d
}

/* ---------- Famílias manuais (etc\painel\familias.json) ---------- */

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FamiliaManual {
    pub id: String,
    pub nome: String,
    pub projetos: Vec<String>,
}

/// O que o usuário decidiu à mão; prevalece sobre o automático.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Familias {
    /// Famílias criadas à mão (os projetos delas saem das automáticas).
    pub familias: Vec<FamiliaManual>,
    /// Nome dado a uma família automática (id automático -> nome).
    pub nomes: BTreeMap<String, String>,
    /// Projetos que não entram em nenhuma família automática.
    pub fora: Vec<String>,
    /// Pares marcados como "não são semelhantes".
    pub ignorados: Vec<(String, String)>,
}

pub fn familias_file(layout: &Layout) -> PathBuf {
    layout.dir(&["etc", "painel", "familias.json"])
}

pub fn load_familias(layout: &Layout) -> Familias {
    fs::read(familias_file(layout)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save_familias(layout: &Layout, f: &Familias) -> Result<(), String> {
    for fam in &f.familias {
        if fam.nome.trim().is_empty() || fam.nome.len() > 100 {
            return Err("Dê um nome de até 100 caracteres à família.".into());
        }
        for p in &fam.projetos {
            super::valid_folder(p)?;
        }
    }
    let json = serde_json::to_vec_pretty(f).map_err(|e| e.to_string())?;
    super::write_atomic(&familias_file(layout), &json)
}

/* ---------- Pontuação ---------- */

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Semelhante {
    pub pasta: String,
    pub score: u32,
    /// "origem" (mesma origem), "muito" ou "semelhante".
    pub nivel: String,
    pub sinais: Vec<String>,
    /// Até 20 arquivos idênticos, os maiores primeiro.
    pub amostra: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Familia {
    pub id: String,
    pub nome: String,
    pub projetos: Vec<String>,
    pub manual: bool,
    /// Arquivos em comum mais relevantes (nomes).
    pub comuns: Vec<String>,
}

/// Dados de um projeto para o cálculo.
pub struct Entrada<'a> {
    pub pasta: &'a str,
    pub digital: &'a Digital,
    pub stack: &'a [String],
    pub raizes: &'a [String],
    pub remoto: Option<&'a str>,
    /// Data do primeiro commit (ou da última modificação), para nomear famílias.
    pub idade: i64,
}

#[derive(Debug, Default)]
pub struct Resultado {
    pub semelhantes: HashMap<String, Vec<Semelhante>>,
    pub familia_de: HashMap<String, String>,
    pub familias: Vec<Familia>,
}

fn jaccard(inter: usize, a: usize, b: usize) -> f64 {
    let uni = a + b - inter;
    if uni == 0 { 0.0 } else { inter as f64 / uni as f64 }
}

fn pair_key(a: usize, b: usize) -> (usize, usize) {
    if a < b { (a, b) } else { (b, a) }
}

/// Hashes que diferenciam projetos. Com 6 projetos ou mais, um conteúdo
/// presente em mais da metade deles é ruído (arquivo padrão de framework).
/// O limite fixo de "mais de 8 projetos" da especificação não é usado: o
/// núcleo próprio do usuário pode estar em mais de 8 sistemas.
fn useful_hashes<'a>(entradas: &'a [Entrada<'a>]) -> Vec<HashSet<&'a str>> {
    let mut freq: HashMap<&str, usize> = HashMap::new();
    let sets: Vec<HashSet<&str>> = entradas
        .iter()
        .map(|e| e.digital.arquivos.values().map(|(_, _, h)| h.as_str()).filter(|h| !h.is_empty()).collect())
        .collect();
    for s in &sets {
        for h in s {
            *freq.entry(h).or_default() += 1;
        }
    }
    let n = entradas.len();
    sets.into_iter().map(|s| s.into_iter().filter(|h| !(n >= 6 && freq[h] * 2 > n)).collect()).collect()
}

/// Calcula os pares semelhantes e as famílias.
pub fn calcular(entradas: &[Entrada], manual: &Familias) -> Resultado {
    let n = entradas.len();
    let hashes = useful_hashes(entradas);
    let paths: Vec<HashSet<&str>> = entradas.iter().map(|e| e.digital.arquivos.keys().map(String::as_str).collect()).collect();
    let deps: Vec<HashSet<&str>> = entradas.iter().map(|e| e.digital.deps.iter().map(String::as_str).collect()).collect();
    let ignorados: HashSet<(String, String)> = manual
        .ignorados
        .iter()
        .map(|(a, b)| if a.to_lowercase() <= b.to_lowercase() { (a.to_lowercase(), b.to_lowercase()) } else { (b.to_lowercase(), a.to_lowercase()) })
        .collect();

    // Interseções por índice invertido (conteúdo e caminho).
    let mut inter_h: HashMap<(usize, usize), usize> = HashMap::new();
    let mut inter_p: HashMap<(usize, usize), usize> = HashMap::new();
    for (sets, out) in [(&hashes, &mut inter_h), (&paths, &mut inter_p)] {
        let mut idx: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, s) in sets.iter().enumerate() {
            for k in s {
                idx.entry(k).or_default().push(i);
            }
        }
        for list in idx.values().filter(|l| l.len() > 1) {
            for x in 0..list.len() {
                for y in x + 1..list.len() {
                    *out.entry(pair_key(list[x], list[y])).or_default() += 1;
                }
            }
        }
    }

    let mut res = Resultado::default();
    let mut ligados: Vec<(usize, usize)> = Vec::new();
    for a in 0..n {
        for b in a + 1..n {
            let (ea, eb) = (&entradas[a], &entradas[b]);
            let par = {
                let (x, y) = (ea.pasta.to_lowercase(), eb.pasta.to_lowercase());
                if x <= y { (x, y) } else { (y, x) }
            };
            if ignorados.contains(&par) {
                continue;
            }
            let ih = inter_h.get(&(a, b)).copied().unwrap_or(0);
            let ip = inter_p.get(&(a, b)).copied().unwrap_or(0);
            let raiz = ea.raizes.iter().any(|r| eb.raizes.contains(r));
            let remoto = matches!((ea.remoto, eb.remoto), (Some(x), Some(y)) if !x.is_empty() && x == y);
            let jf = jaccard(ih, hashes[a].len(), hashes[b].len());
            let jp = jaccard(ip, paths[a].len(), paths[b].len());
            let id = deps[a].intersection(&deps[b]).count();
            let jd = if deps[a].is_empty() || deps[b].is_empty() { 0.0 } else { jaccard(id, deps[a].len(), deps[b].len()) };
            let st = (!ea.stack.is_empty() && ea.stack == eb.stack) as u32 as f64;
            let mut score = (100.0 * (0.55 * jf + 0.25 * jp + 0.15 * jd + 0.05 * st)).round() as u32;
            let nivel = if raiz || remoto {
                score = 100;
                "origem"
            } else if score >= 60 {
                "muito"
            } else if score >= 35 || ih >= MIN_IDENTICOS {
                "semelhante"
            } else {
                continue;
            };
            let mut sinais = Vec::new();
            if raiz {
                sinais.push("mesmo commit inicial".to_string());
            }
            if remoto {
                sinais.push("mesmo repositório remoto".to_string());
            }
            if ih > 0 {
                sinais.push(format!("{ih} arquivo(s) idêntico(s)"));
            }
            if jp >= 0.1 {
                sinais.push(format!("estrutura {:.0}% igual", jp * 100.0));
            }
            if jd >= 0.3 {
                sinais.push(format!("dependências {:.0}% iguais", jd * 100.0));
            }
            if st > 0.0 {
                sinais.push("mesma stack".to_string());
            }
            let amostra = |x: &Entrada, y_set: &HashSet<&str>| -> Vec<String> {
                let mut v: Vec<(&String, u64)> = x
                    .digital
                    .arquivos
                    .iter()
                    .filter(|(_, (_, _, h))| !h.is_empty() && y_set.contains(h.as_str()))
                    .map(|(p, (s, _, _))| (p, *s))
                    .collect();
                v.sort_by(|p, q| q.1.cmp(&p.1).then(p.0.cmp(q.0)));
                v.into_iter().take(20).map(|(p, _)| p.clone()).collect()
            };
            let common: HashSet<&str> = hashes[a].intersection(&hashes[b]).copied().collect();
            for (x, y) in [(a, b), (b, a)] {
                res.semelhantes.entry(entradas[x].pasta.to_string()).or_default().push(Semelhante {
                    pasta: entradas[y].pasta.to_string(),
                    score,
                    nivel: nivel.into(),
                    sinais: sinais.clone(),
                    amostra: amostra(&entradas[x], &common),
                });
            }
            ligados.push((a, b));
        }
    }
    for v in res.semelhantes.values_mut() {
        v.sort_by(|x, y| y.score.cmp(&x.score).then(x.pasta.cmp(&y.pasta)));
    }

    // Famílias automáticas: componentes conexos (union-find), sem os projetos
    // que estão numa família manual ou marcados como "fora".
    let fixos: HashSet<String> = manual
        .familias
        .iter()
        .flat_map(|f| f.projetos.iter().map(|p| p.to_lowercase()))
        .chain(manual.fora.iter().map(|p| p.to_lowercase()))
        .collect();
    let mut pai: Vec<usize> = (0..n).collect();
    fn raiz(pai: &mut [usize], mut x: usize) -> usize {
        while pai[x] != x {
            pai[x] = pai[pai[x]];
            x = pai[x];
        }
        x
    }
    for (a, b) in ligados {
        if fixos.contains(&entradas[a].pasta.to_lowercase()) || fixos.contains(&entradas[b].pasta.to_lowercase()) {
            continue;
        }
        let (ra, rb) = (raiz(&mut pai, a), raiz(&mut pai, b));
        if ra != rb {
            pai[ra] = rb;
        }
    }
    let mut grupos: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..n {
        let r = raiz(&mut pai, i);
        grupos.entry(r).or_default().push(i);
    }
    let manual_sets: Vec<(BTreeSet<String>, &FamiliaManual)> =
        manual.familias.iter().map(|f| (f.projetos.iter().map(|p| p.to_lowercase()).collect(), f)).collect();
    for membros in grupos.values().filter(|m| m.len() > 1) {
        let mut nomes: Vec<String> = membros.iter().map(|&i| entradas[i].pasta.to_string()).collect();
        nomes.sort_by_key(|p| p.to_lowercase());
        let id = format!("auto-{}", nomes[0].to_lowercase());
        let comuns = comuns(entradas, membros, &hashes);
        let nome = manual.nomes.get(&id).cloned().unwrap_or_else(|| {
            comuns
                .iter()
                .map(|c| c.rsplit('/').next().unwrap_or(c))
                .map(|f| f.rsplit_once('.').map_or(f, |(s, _)| s))
                .find(|s| !GENERICOS.contains(&s.to_lowercase().as_str()) && s.len() > 2)
                .map(|s| format!("família {s}"))
                .unwrap_or_else(|| {
                    let velho = membros.iter().min_by_key(|&&i| entradas[i].idade).map(|&i| entradas[i].pasta).unwrap_or("");
                    format!("Família de {velho}")
                })
        });
        res.familias.push(Familia { id, nome, projetos: nomes, manual: false, comuns });
    }
    for (set, f) in &manual_sets {
        let membros: Vec<usize> = (0..n).filter(|&i| set.contains(&entradas[i].pasta.to_lowercase())).collect();
        let mut projetos: Vec<String> = membros.iter().map(|&i| entradas[i].pasta.to_string()).collect();
        projetos.sort_by_key(|p| p.to_lowercase());
        res.familias.push(Familia {
            id: f.id.clone(),
            nome: f.nome.clone(),
            projetos,
            manual: true,
            comuns: comuns(entradas, &membros, &hashes),
        });
    }
    res.familias.sort_by_key(|f| f.nome.to_lowercase());
    for f in &res.familias {
        for p in &f.projetos {
            res.familia_de.insert(p.clone(), f.id.clone());
        }
    }
    res
}

/// Até 8 arquivos idênticos presentes em mais membros da família (os maiores primeiro).
fn comuns(entradas: &[Entrada], membros: &[usize], hashes: &[HashSet<&str>]) -> Vec<String> {
    let mut cont: HashMap<&str, (usize, u64, &str)> = HashMap::new();
    for &i in membros {
        for (p, (s, _, h)) in &entradas[i].digital.arquivos {
            if h.is_empty() || !hashes[i].contains(h.as_str()) {
                continue;
            }
            let e = cont.entry(h.as_str()).or_insert((0, *s, p.as_str()));
            e.0 += 1;
        }
    }
    let mut v: Vec<(usize, u64, &str)> = cont.into_values().filter(|(c, _, _)| *c > 1).collect();
    v.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(a.2.cmp(b.2)));
    v.into_iter().take(8).map(|(_, _, p)| p.to_string()).collect()
}

/* ---------- Comparar dois projetos ---------- */

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Comparacao {
    pub identicos: Vec<String>,
    pub diferentes: Vec<String>,
    pub so_a: Vec<String>,
    pub so_b: Vec<String>,
    /// Alguma lista foi cortada em 2.000 itens.
    pub cortado: bool,
}

const MAX_LISTA: usize = 2000;

/// Arquivos idênticos, com mesmo caminho e conteúdo diferente, e só em A ou B.
/// Usa a impressão digital (arquivos fora de 200 B a 512 KB comparam pelo tamanho).
pub fn comparar(a: &Digital, b: &Digital) -> Comparacao {
    let mut c = Comparacao::default();
    for (p, (sa, _, ha)) in &a.arquivos {
        match b.arquivos.get(p) {
            Some((sb, _, hb)) => {
                let igual = if ha.is_empty() || hb.is_empty() { sa == sb && ha == hb } else { ha == hb };
                if igual { c.identicos.push(p.clone()) } else { c.diferentes.push(p.clone()) }
            }
            None => c.so_a.push(p.clone()),
        }
    }
    c.so_b = b.arquivos.keys().filter(|p| !a.arquivos.contains_key(*p)).cloned().collect();
    for l in [&mut c.identicos, &mut c.diferentes, &mut c.so_a, &mut c.so_b] {
        if l.len() > MAX_LISTA {
            l.truncate(MAX_LISTA);
            c.cortado = true;
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Digital de mentira: (caminho, conteúdo) -> hash do conteúdo.
    fn dig(files: &[(&str, &str)], deps: &[&str]) -> Digital {
        Digital {
            arquivos: files.iter().map(|(p, c)| (p.to_string(), (300, 0, format!("{:x}", Sha256::digest(c.as_bytes()))[..16].to_string()))).collect(),
            deps: deps.iter().map(|d| d.to_string()).collect(),
            ..Default::default()
        }
    }

    fn entrada<'a>(pasta: &'a str, d: &'a Digital, stack: &'a [String], raizes: &'a [String]) -> Entrada<'a> {
        Entrada { pasta, digital: d, stack, raizes, remoto: None, idade: 0 }
    }

    /// A e B compartilham um núcleo de 20 arquivos; C é um Laravel puro.
    fn tres() -> (Digital, Digital, Digital) {
        let nucleo: Vec<(String, String)> = (0..20).map(|i| (format!("custom/nucleo{i}.php"), format!("<?php // núcleo {i}"))).collect();
        let mut a: Vec<(&str, &str)> = nucleo.iter().map(|(p, c)| (p.as_str(), c.as_str())).collect();
        let mut b = a.clone();
        let extra_a: Vec<(String, String)> = (0..60).map(|i| (format!("a/tela{i}.php"), format!("a {i}"))).collect();
        let extra_b: Vec<(String, String)> = (0..80).map(|i| (format!("b/pag{i}.php"), format!("b {i}"))).collect();
        a.extend(extra_a.iter().map(|(p, c)| (p.as_str(), c.as_str())));
        b.extend(extra_b.iter().map(|(p, c)| (p.as_str(), c.as_str())));
        let c: Vec<(String, String)> = (0..50).map(|i| (format!("app/Http/C{i}.php"), format!("laravel {i}"))).collect();
        let c: Vec<(&str, &str)> = c.iter().map(|(p, x)| (p.as_str(), x.as_str())).collect();
        (dig(&a, &[]), dig(&b, &[]), dig(&c, &["laravel/framework"]))
    }

    #[test]
    fn shared_core_is_similar_and_laravel_is_not() {
        let (a, b, c) = tres();
        let php = vec!["php".to_string()];
        let lar = vec!["laravel".to_string(), "php".to_string()];
        let none: Vec<String> = vec![];
        let e = [entrada("aeroporto", &a, &php, &none), entrada("escola", &b, &php, &none), entrada("loja", &c, &lar, &none)];
        let r = calcular(&e, &Familias::default());
        let s = &r.semelhantes["aeroporto"];
        assert_eq!(s.len(), 1);
        assert_eq!((s[0].pasta.as_str(), s[0].nivel.as_str()), ("escola", "semelhante"));
        assert!(s[0].sinais.iter().any(|x| x == "20 arquivo(s) idêntico(s)"), "{:?}", s[0].sinais);
        assert_eq!(s[0].amostra.len(), 20);
        assert!(!r.semelhantes.contains_key("loja"));
        assert_eq!(r.familias.len(), 1);
        assert_eq!(r.familias[0].projetos, ["aeroporto", "escola"]);
        assert!(r.familias[0].nome.starts_with("família nucleo"), "{}", r.familias[0].nome);
        assert_eq!(r.familia_de["escola"], "auto-aeroporto");
    }

    #[test]
    fn same_origin_by_root_commit_and_manual_rules() {
        let x = dig(&[("a.txt", "x")], &[]);
        let y = dig(&[("b.txt", "y")], &[]);
        let php = vec!["php".to_string()];
        let r1 = vec!["abc123".to_string()];
        let r2 = vec!["abc123".to_string(), "zzz".to_string()];
        let e = [entrada("um", &x, &php, &r1), entrada("dois", &y, &php, &r2)];
        let r = calcular(&e, &Familias::default());
        assert_eq!((r.semelhantes["um"][0].score, r.semelhantes["um"][0].nivel.as_str()), (100, "origem"));
        assert_eq!(r.familias[0].nome, "Família de um"); // sem arquivo em comum: pelo mais antigo
        // Renomear a automática, depois ignorar o par.
        let mut m = Familias::default();
        m.nomes.insert("auto-dois".into(), "Meus sistemas".into());
        assert_eq!(calcular(&e, &m).familias[0].nome, "Meus sistemas");
        m.ignorados.push(("UM".into(), "dois".into()));
        let r = calcular(&e, &m);
        assert!(r.semelhantes.is_empty() && r.familias.is_empty());
        // Família manual: prevalece e aparece mesmo sem semelhança.
        let m = Familias { familias: vec![FamiliaManual { id: "m1".into(), nome: "Clientes".into(), projetos: vec!["um".into(), "dois".into()] }], ..Default::default() };
        let r = calcular(&e, &m);
        assert_eq!(r.familias.len(), 1);
        assert!(r.familias[0].manual && r.familias[0].nome == "Clientes");
    }

    #[test]
    fn universal_files_are_discarded() {
        // 7 projetos: um arquivo igual em todos não conta; o par com núcleo próprio conta.
        let comum = ("public/robots.txt", "User-agent: *");
        let mut ds = Vec::new();
        for i in 0..7 {
            let mut f: Vec<(String, String)> = vec![(comum.0.into(), comum.1.into())];
            f.extend((0..30).map(|k| (format!("p{i}/x{k}.php"), format!("{i}-{k}"))));
            if i < 2 {
                f.extend((0..16).map(|k| (format!("core/c{k}.php"), format!("core {k}"))));
            }
            let f: Vec<(&str, &str)> = f.iter().map(|(p, c)| (p.as_str(), c.as_str())).collect();
            ds.push(dig(&f, &[]));
        }
        let none: Vec<String> = vec![];
        let nomes = ["p0", "p1", "p2", "p3", "p4", "p5", "p6"];
        let e: Vec<Entrada> = ds.iter().zip(nomes).map(|(d, n)| entrada(n, d, &none, &none)).collect();
        let r = calcular(&e, &Familias::default());
        assert_eq!(r.semelhantes["p0"].len(), 1);
        assert!(r.semelhantes["p0"][0].sinais.contains(&"16 arquivo(s) idêntico(s)".to_string()));
        assert!(!r.semelhantes.contains_key("p2"));
    }

    #[test]
    fn fingerprint_reads_folder_and_compare() {
        let dir = std::env::temp_dir().join("jjphpmy-painel-digital");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("vendor")).unwrap();
        fs::create_dir_all(dir.join("src")).unwrap();
        let big = "x".repeat(300);
        fs::write(dir.join("src").join("a.php"), format!("{big}\r\nfim")).unwrap();
        fs::write(dir.join("vendor").join("lib.php"), &big).unwrap();
        fs::write(dir.join("LICENSE"), &big).unwrap();
        fs::write(dir.join("peq.txt"), "pequeno").unwrap();
        fs::write(dir.join("composer.json"), r#"{"require":{"php":"^8","monolog/monolog":"^3"}}"#).unwrap();
        let d = fingerprint(&dir, None);
        assert!(d.arquivos.contains_key("src/a.php") && !d.arquivos.contains_key("vendor/lib.php") && !d.arquivos.contains_key("LICENSE"));
        assert_eq!(d.arquivos["peq.txt"].2, ""); // pequeno demais para o hash
        assert_eq!(d.deps, ["monolog/monolog"]);
        // CRLF e LF dão o mesmo hash.
        let h1 = d.arquivos["src/a.php"].2.clone();
        fs::write(dir.join("src").join("a.php"), format!("{big}\nfim")).unwrap();
        assert_eq!(fingerprint(&dir, None).arquivos["src/a.php"].2, h1);

        let mut outro = d.clone();
        outro.arquivos.insert("src/a.php".into(), (999, 0, "ffffffffffffffff".into()));
        outro.arquivos.insert("so-b.txt".into(), (1, 0, String::new()));
        outro.arquivos.remove("peq.txt");
        let c = comparar(&d, &outro);
        assert_eq!(c.diferentes, ["src/a.php"]);
        assert_eq!(c.so_a, ["peq.txt"]);
        assert_eq!(c.so_b, ["so-b.txt"]);
        assert!(c.identicos.contains(&"composer.json".to_string()));
        let _ = fs::remove_dir_all(&dir);
    }
}
