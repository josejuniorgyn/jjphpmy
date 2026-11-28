// Ponte da página web: o painel.js é o mesmo da aba "Painel de Projetos" do
// app; aqui as chamadas do app (invoke) viram pedidos ao api.php. O que só
// existe no app (abrir pasta, editar famílias, PHP por site, Compartilhar)
// fica escondido (window.PAINEL_WEB).
window.PAINEL_WEB = true;

const $ = (sel) => document.querySelector(sel);

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

let toastTimer;
function toast(message, isError = false) {
  const box = $("#toast");
  box.textContent = String(message);
  box.classList.toggle("error", isError);
  box.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (box.hidden = true), isError ? 8000 : 3500);
}

/** O mesmo formato que o painel.js usa no app (só o que ele lê). */
let config = { settings: { language: "pt-BR" }, sitePhp: {}, installed: [] };
let WEB_WWW = "";

async function api(params, corpo) {
  const url = `api.php?${new URLSearchParams(params)}`;
  const r = await fetch(url, corpo === undefined
    ? { credentials: "same-origin" }
    : { method: "POST", credentials: "same-origin", headers: { "Content-Type": "application/json" }, body: JSON.stringify(corpo) });
  let dados;
  try {
    dados = await r.json();
  } catch {
    // Sem PHP, o Apache/Nginx devolve o próprio arquivo ou uma página de erro.
    throw new Error("Instale o PHP na aba Pacotes do JJPHPMY para usar o painel.");
  }
  if (!r.ok) throw new Error(dados?.erro ?? `Erro ${r.status}`);
  return dados;
}

async function invoke(cmd, a = {}) {
  const p = a.pasta;
  switch (cmd) {
    case "painel_overview":
    case "painel_rescan":
      return api({ acao: "overview" });
    case "painel_project":
      return api({ acao: "projeto", pasta: p });
    case "painel_commits":
      return api({ acao: "commits", pasta: p, branch: a.branch ?? "", skip: a.skip ?? 0, limite: a.limite ?? 50, busca: a.busca ?? "", autor: a.autor ?? "" });
    case "painel_commit_files":
      return api({ acao: "commit", pasta: p, hash: a.hash });
    case "painel_commit_diff":
      return api({ acao: "diff", pasta: p, hash: a.hash, caminho: a.caminho, revelar: a.revelar ? 1 : 0 });
    case "painel_stats":
      return api({ acao: "stats", pasta: p });
    case "painel_tree":
      return api({ acao: "arvore", pasta: p, dir: a.dir ?? "" });
    case "painel_file":
      return api({ acao: "arquivo", pasta: p, caminho: a.caminho, revelar: a.revelar ? 1 : 0 });
    case "painel_find":
      return api({ acao: "buscar", pasta: p, termo: a.termo });
    case "painel_compare":
      return api({ acao: "comparar", a: a.a, b: a.b });
    case "painel_set_projeto": {
      await api({ acao: "marcar" }, { pasta: p, projeto: a.projeto });
      // O app refaz a varredura da pasta quando abrir; aqui só muda a marcação.
      const d = PAINEL.dados;
      const item = d?.projetos.find((x) => x.pasta === p);
      if (item) item.naoProjeto = !a.projeto;
      if (a.projeto) toast("Abra o JJPHPMY para analisar esta pasta de novo.");
      return d;
    }
    case "painel_open_vscode": {
      const item = PAINEL.dados?.projetos.find((x) => x.pasta === p);
      const base = (item?.caminho ?? `${WEB_WWW}/${p}`).replaceAll("\\", "/");
      const alvo = a.caminho ? `${base}/${a.caminho}:${a.linha || 1}` : base;
      location.href = `vscode://file/${encodeURI(alvo)}`;
      return "Abrindo no VS Code...";
    }
    case "shared_sites":
      return {};
    default:
      throw new Error("Esta ação só existe no app JJPHPMY.");
  }
}

const listen = async () => () => {};
/** No app mostra o PHP por site e o Compartilhar; na web não há. */
function siteTools() {
  return el("span");
}

window.__TAURI__ = {
  opener: { openUrl: async (u) => void window.open(u, "_blank", "noopener,noreferrer") },
};
