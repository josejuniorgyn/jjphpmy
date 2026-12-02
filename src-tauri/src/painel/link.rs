//! Deep link `jjphpmy://` (Etapa 12): a página web do painel abre o projeto no
//! app. O link **só navega** (mostra a janela e o projeto ou a aba IA dele):
//! nunca carrega orientação, nunca envia nem roda nada. Aceita só
//! `jjphpmy://projeto/{pasta}` e `jjphpmy://projeto/{pasta}/ia`, com a pasta
//! (subpastas como `%2F`) validada como qualquer pasta do painel.

use std::sync::{Mutex, OnceLock};

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Destino {
    pub pasta: String,
    /// "resumo" ou "ia".
    pub aba: String,
}

/// `%XX` → bytes (UTF-8). `None` se a sequência for inválida.
fn decodificar(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(h, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Lê o link. Qualquer formato diferente dos dois aceitos dá `None`.
pub fn parse(url: &str) -> Option<Destino> {
    let resto = url.strip_prefix("jjphpmy://projeto/")?;
    // Sem consulta, fragmento, barras invertidas nem espaços.
    if resto.contains(['?', '#', '\\', ' ']) || resto.len() > 600 {
        return None;
    }
    let resto = resto.strip_suffix('/').unwrap_or(resto);
    let partes: Vec<&str> = resto.split('/').collect();
    let (pasta, aba) = match partes.as_slice() {
        [p] => (*p, "resumo"),
        [p, "ia"] => (*p, "ia"),
        _ => return None,
    };
    let pasta = decodificar(pasta)?;
    super::valid_folder(&pasta).ok()?;
    Some(Destino { pasta, aba: aba.into() })
}

/// Link recebido que a tela ainda não buscou (o app pode ter sido aberto pelo link).
pub fn pendente() -> &'static Mutex<Option<Destino>> {
    static P: OnceLock<Mutex<Option<Destino>>> = OnceLock::new();
    P.get_or_init(Default::default)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_project_links() {
        assert_eq!(parse("jjphpmy://projeto/minha-loja"), Some(Destino { pasta: "minha-loja".into(), aba: "resumo".into() }));
        assert_eq!(parse("jjphpmy://projeto/minha-loja/ia"), Some(Destino { pasta: "minha-loja".into(), aba: "ia".into() }));
        assert_eq!(parse("jjphpmy://projeto/minha-loja/"), Some(Destino { pasta: "minha-loja".into(), aba: "resumo".into() }));
        assert_eq!(parse("jjphpmy://projeto/meucliente%2Fsistema%2Fbackend/ia").unwrap().pasta, "meucliente/sistema/backend");
        assert_eq!(parse("jjphpmy://projeto/a%C3%A7%C3%A3o").unwrap().pasta, "ação");
        for ruim in [
            "jjphpmy://projeto/..",
            "jjphpmy://projeto/%2E%2E",
            "jjphpmy://projeto/a%2F..%2Fb",
            "jjphpmy://projeto/a/b",
            "jjphpmy://projeto//a",
            "jjphpmy://projeto/a//ia",
            "jjphpmy://projeto/_jjphpmy",
            "jjphpmy://projeto/.git",
            "jjphpmy://projeto/a/ia?orientacao=del",
            "jjphpmy://projeto/a#x",
            "jjphpmy://projeto/a/rodar",
            "jjphpmy://projeto/",
            "jjphpmy://ia/a",
            "http://projeto/a",
            "jjphpmy://projeto/C%3A%5Cwindows",
            "jjphpmy://projeto/a%zz",
        ] {
            assert!(parse(ruim).is_none(), "{ruim}");
        }
    }
}
