// Início da página web: idioma, links do phpMyAdmin/Adminer e rotas
// (#/p/{pasta} e #/p/{pasta}/{aba}: o voltar do navegador funciona e o link
// pode ir para os favoritos).

let dict = {};

function traduzirTexto(node) {
  const s = node.nodeValue.replace(/\s+/g, " ").trim();
  if (s && dict[s]) node.nodeValue = node.nodeValue.match(/^\s*/)[0] + dict[s] + node.nodeValue.match(/\s*$/)[0];
}

function traduzir(root) {
  if (root.nodeType === Node.TEXT_NODE) return traduzirTexto(root);
  if (root.nodeType !== Node.ELEMENT_NODE) return;
  const w = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let n = w.nextNode(); n; n = w.nextNode()) traduzirTexto(n);
  for (const e of [root, ...root.querySelectorAll("[placeholder],[title]")]) {
    for (const attr of ["placeholder", "title"]) {
      const v = e.getAttribute?.(attr);
      if (v && dict[v]) e.setAttribute(attr, dict[v]);
    }
  }
}

async function carregarIdioma(lang) {
  if (!lang || lang === "pt-BR" || !/^[a-zA-Z-]{2,10}$/.test(lang)) return;
  try {
    dict = await (await fetch(`i18n/${lang}.json`)).json();
  } catch {
    return;
  }
  document.documentElement.lang = lang;
  traduzir(document.body);
  new MutationObserver((ms) => {
    for (const m of ms) for (const n of m.addedNodes) traduzir(n);
  }).observe(document.body, { childList: true, subtree: true });
}

/* Rotas: abrir/fechar projeto muda o endereço. */
const abrirProjetoApp = abrirProjeto;
const voltarGeralApp = voltarGeral;
const trocarAbaApp = trocarAba;
let rotaInterna = false;

function rota(pasta, aba) {
  const h = pasta ? `#/p/${encodeURIComponent(pasta)}${aba && aba !== "resumo" ? `/${aba}` : ""}` : "#/";
  if (location.hash !== h) {
    rotaInterna = true;
    location.hash = h;
  }
}

abrirProjeto = async (pasta, aba = "resumo") => {
  rota(pasta, aba);
  return abrirProjetoApp(pasta, aba);
};
voltarGeral = () => {
  rota(null);
  return voltarGeralApp();
};
trocarAba = (id, extra) => {
  if (PAINEL.pasta) rota(PAINEL.pasta, id);
  return trocarAbaApp(id, extra);
};

function seguirRota() {
  const m = location.hash.match(/^#\/p\/([^/]+)(?:\/([a-z]+))?/);
  if (m) {
    const pasta = decodeURIComponent(m[1]);
    const aba = m[2] || "resumo";
    if (PAINEL.pasta !== pasta) abrirProjetoApp(pasta, aba);
    else if (PAINEL.aba !== aba && PAINEL.detalhe) trocarAbaApp(aba);
  } else if (PAINEL.pasta) {
    voltarGeralApp();
  }
}

window.addEventListener("hashchange", () => {
  if (rotaInterna) {
    rotaInterna = false;
    return;
  }
  seguirRota();
});

(async () => {
  try {
    const c = await api({ acao: "config" });
    config.settings.language = c.idioma;
    config.sitePhp = c.sitePhp ?? {};
    WEB_WWW = c.www;
    const links = $("#web-links");
    for (const [nome, url] of Object.entries(c.ferramentas ?? {})) {
      const a = el("a", "tab", nome);
      a.href = url;
      a.target = "_blank";
      a.rel = "noopener noreferrer";
      links.append(a);
    }
    await carregarIdioma(c.idioma);
  } catch (err) {
    toast(err.message ?? err, true);
  }
  abrirPainel();
  seguirRota();
  // Sem a varredura do app (cache), a API manda um aviso.
  setTimeout(() => {
    const aviso = PAINEL.dados?.aviso;
    if (aviso) {
      const p = $("#web-aviso");
      p.textContent = aviso;
      p.hidden = false;
    }
  }, 1500);
})();
