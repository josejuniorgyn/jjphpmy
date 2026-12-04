// Aba "Painel de Projetos": visão geral das pastas de www e o painel de cada
// projeto (Resumo, Commits, Arquivos). Usa o que main.js define ($, el, toast,
// invoke, listen, config, siteTools). Dados vindos de arquivos e do git são
// mostrados com textContent; o README passa pelo DOMPurify.

const PAINEL = {
  dados: null, // projetos.json (comando painel_overview)
  pasta: null, // projeto aberto (null = painel geral)
  detalhe: null,
  aba: "resumo",
  visao: lerPref("painel.visao", "grade"),
  ocultos: false, // árvore: mostrar vendor, node_modules...
  progresso: "",
};

const STACK_NOMES = {
  laravel: "Laravel", symfony: "Symfony", wordpress: "WordPress", vue: "Vue", react: "React",
  svelte: "Svelte", node: "Node", php: "PHP", python: "Python", outro: "Outro",
};

/* ---------- Utilidades ---------- */

/** Tradução de um pedaço de texto que vai montado com valores (o dicionário do
 *  main.js ou do web-inicio.js só traduz frases inteiras do DOM). */
/**
 * Confirmação. No app usa o diálogo nativo do Tauri: o confirm() da webview
 * não aparece e responde "sim" sozinho (visto no teste do orquestrador em
 * 2026-11-28). Na página web (navegador), o confirm() normal.
 */
async function confirmar(mensagem) {
  const ask = window.__TAURI__?.dialog?.ask;
  if (ask) return ask(mensagem, { title: "JJPHPMY", kind: "warning", okLabel: "Sim", cancelLabel: "Cancelar" });
  // Dentro do app sem o diálogo nativo: recusa (o confirm() da webview diria "sim" sozinho).
  if (window.__TAURI__) {
    toast("Não foi possível mostrar a confirmação. Nada foi feito.", true);
    return false;
  }
  return window.confirm(mensagem);
}

/** Pede um texto numa caixa da própria página (o prompt() também não aparece no app). */
function pedirTexto(mensagem, inicial = "", multilinha = false) {
  return new Promise((resolver) => {
    const d = el("dialog", "pedir-texto");
    const form = el("form");
    form.method = "dialog";
    const campo = el(multilinha ? "textarea" : "input");
    if (!multilinha) campo.type = "text";
    else campo.rows = 4;
    campo.value = inicial;
    campo.setAttribute("aria-label", mensagem);
    const ok = botao("OK", "primary", () => {});
    ok.type = "submit";
    ok.value = "ok";
    const cancelar = botao("Cancelar", "secondary", () => d.close("cancelar"));
    const acoes = el("div", "inline-actions");
    acoes.append(ok, cancelar);
    form.append(el("p", null, mensagem), campo, acoes);
    d.append(form);
    d.addEventListener("close", () => {
      resolver(d.returnValue === "ok" ? campo.value : null);
      d.remove();
    });
    document.body.append(d);
    d.showModal();
    campo.focus();
    campo.select?.();
  });
}

/** Texto com valores: traduz o modelo ("Aprovar {fase} e seguir") e troca os {nomes}. */
function tf(modelo, valores = {}) {
  // Uma passada só: um valor que contenha "{n}" não é trocado de novo.
  return t(modelo).replace(/\{(\w+)\}/g, (m, k) => (k in valores ? String(valores[k]) : m));
}

function t(texto) {
  try {
    return (typeof dict !== "undefined" && dict[texto]) || texto;
  } catch {
    return texto;
  }
}

function lerPref(chave, padrao) {
  try {
    return localStorage.getItem(chave) ?? padrao;
  } catch {
    return padrao;
  }
}

function gravarPref(chave, valor) {
  try {
    localStorage.setItem(chave, valor);
  } catch {
    /* sem armazenamento: só não lembra a escolha */
  }
}

function idioma() {
  return config?.settings?.language || "pt-BR";
}

function tamanho(bytes) {
  if (!bytes) return "0 B";
  const u = ["B", "KB", "MB", "GB", "TB"];
  const i = Math.min(u.length - 1, Math.floor(Math.log(bytes) / Math.log(1024)));
  return `${(bytes / 1024 ** i).toLocaleString(idioma(), { maximumFractionDigits: i ? 1 : 0 })} ${u[i]}`;
}

function relativo(unix) {
  if (!unix) return "";
  const diff = unix - Date.now() / 1000;
  const fmt = new Intl.RelativeTimeFormat(idioma(), { numeric: "auto" });
  for (const [seg, unidade] of [[31536000, "year"], [2592000, "month"], [86400, "day"], [3600, "hour"], [60, "minute"]]) {
    if (Math.abs(diff) >= seg) return fmt.format(Math.round(diff / seg), unidade);
  }
  return fmt.format(0, "minute");
}

function dataHora(unix) {
  return unix ? new Date(unix * 1000).toLocaleString(idioma()) : "";
}

function botao(texto, classe, acao, titulo) {
  const b = el("button", classe, texto);
  b.type = "button";
  if (titulo) b.title = titulo;
  b.addEventListener("click", (e) => {
    e.stopPropagation();
    acao(e);
  });
  return b;
}

function abrirUrl(url) {
  window.__TAURI__.opener.openUrl(url).catch((err) => toast(err, true));
}

function copiar(texto, aviso = "Copiado.") {
  navigator.clipboard.writeText(texto).then(() => toast(aviso), (err) => toast(err, true));
}

function selo(texto, classe = "") {
  return el("span", `pp-selo ${classe}`.trim(), texto);
}

function selosStack(p) {
  return p.stack.map((s) => {
    const v = p.stackDetalhe?.[s];
    return selo(v && s !== "php" ? `${STACK_NOMES[s] ?? s} ${v}` : STACK_NOMES[s] ?? s, `stack-${s}`);
  });
}

/** PHP escolhido para o site (aba Configurações → Hosts virtuais), se houver. */
function phpDoSite(p) {
  const k = p.host && config?.sitePhp?.[p.host];
  return k ? `PHP ${k.split("-").slice(0, -1).join("-")}` : null;
}

/* ---------- Painel geral ---------- */

const filtro = { busca: "", stack: "", git: "", atividade: "", familia: "", ordem: lerPref("painel.ordem", "commit"), naoProjetos: false, agrupar: lerPref("painel.agrupar", "0") === "1" };

function montarGeral() {
  const box = $("#painel-geral");
  box.replaceChildren();

  const topo = el("div", "pg-topo");
  const resumo = el("div", "pg-resumo");
  resumo.id = "pg-resumo";
  const status = el("div", "pg-status");
  const quando = el("span", "hint");
  quando.id = "pg-quando";
  const progresso = el("span", "hint");
  progresso.id = "pg-progresso";
  const atualizar = botao("Atualizar", "secondary", async (e) => {
    e.currentTarget.disabled = true;
    await carregarGeral(true);
    e.currentTarget.disabled = false;
  }, "Varre todos os projetos de novo");
  status.append(quando, progresso, atualizar);
  if (!window.PAINEL_WEB) status.append(botao("Monitor de IA", "secondary", () => abrirMonitor(), "Execuções de IA e alterações não commitadas de todos os projetos"));
  topo.append(resumo, status);
  const graf = el("div", "pg-grafico");
  graf.id = "pg-grafico";
  graf.title = "Commits por semana (12 semanas), pelos 5 projetos mais ativos";
  graf.append(el("canvas"));

  const barra = el("div", "pg-filtros");
  const busca = el("input");
  busca.type = "search";
  busca.id = "pg-busca";
  busca.placeholder = "Buscar projeto (atalho: /)";
  busca.value = filtro.busca;
  busca.addEventListener("input", () => {
    filtro.busca = busca.value;
    renderLista();
  });
  const sel = (id, opcoes, chave) => {
    const s = el("select");
    s.id = id;
    for (const [v, t] of opcoes) s.append(new Option(t, v));
    s.value = filtro[chave];
    s.addEventListener("change", () => {
      filtro[chave] = s.value;
      if (chave === "ordem") gravarPref("painel.ordem", s.value);
      renderLista();
    });
    return s;
  };
  const stacks = [["", "Todas as stacks"], ...Object.entries(STACK_NOMES)];
  barra.append(
    busca,
    sel("pg-stack", stacks, "stack"),
    sel("pg-git", [["", "Git: todos"], ["com", "Com git"], ["sem", "Sem git"], ["sujo", "Com alterações"]], "git"),
    sel("pg-atividade", [["", "Qualquer atividade"], ["7", "Commits em 7 dias"], ["30", "Commits em 30 dias"], ["parado", "Parado há mais de 90 dias"]], "atividade"),
    sel("pg-ordem", [
      ["commit", "Mais recente"],
      ["antigo", "Menos recente"],
      ["nome", "Nome (A–Z)"],
      ["nome-desc", "Nome (Z–A)"],
      ["commits30", "Mais commits em 30 dias"],
      ["tamanho", "Tamanho"],
    ], "ordem"),
  );
  const famSel = el("select");
  famSel.id = "pg-familia";
  famSel.addEventListener("change", () => {
    filtro.familia = famSel.value;
    renderLista();
  });
  barra.insertBefore(famSel, barra.querySelector("#pg-ordem"));
  const agrupar = el("label", "check");
  const agruparBox = el("input");
  agruparBox.type = "checkbox";
  agruparBox.checked = filtro.agrupar;
  agruparBox.addEventListener("change", () => {
    filtro.agrupar = agruparBox.checked;
    gravarPref("painel.agrupar", filtro.agrupar ? "1" : "0");
    renderLista();
  });
  agrupar.append(agruparBox, " Agrupar por família");
  const visao = botao(PAINEL.visao === "grade" ? "Ver em lista" : "Ver em grade", "link", () => {
    PAINEL.visao = PAINEL.visao === "grade" ? "lista" : "grade";
    gravarPref("painel.visao", PAINEL.visao);
    visao.textContent = PAINEL.visao === "grade" ? "Ver em lista" : "Ver em grade";
    renderLista();
  });
  const naoProj = el("label", "check");
  const naoBox = el("input");
  naoBox.type = "checkbox";
  naoBox.checked = filtro.naoProjetos;
  naoBox.addEventListener("change", () => {
    filtro.naoProjetos = naoBox.checked;
    renderLista();
  });
  naoProj.append(naoBox, " Mostrar pastas que não são projeto");
  barra.append(visao, agrupar, naoProj);

  const lista = el("div");
  lista.id = "pg-lista";
  box.append(topo, graf, barra, lista);
}

function renderResumo() {
  const r = PAINEL.dados?.resumo;
  const box = $("#pg-resumo");
  if (!r || !box) return;
  const item = (valor, rotulo, titulo) => {
    const d = el("div", "pg-num");
    d.append(el("strong", null, String(valor)), el("span", null, rotulo));
    if (titulo) d.title = titulo;
    return d;
  };
  box.replaceChildren(
    item(r.total, "projetos"),
    item(r.comGit, "com git"),
    item(r.total - r.comGit, "sem git"),
    item(r.commits7d, "commits em 7 dias"),
    item(r.commits30d, "commits em 30 dias"),
    item(r.sujos, "com alterações", "Projetos com alterações não commitadas"),
    item(r.parados90d, "parados", "Sem commit e sem arquivo modificado há mais de 90 dias"),
  );
  $("#pg-quando").textContent = PAINEL.dados.geradoEm ? `${t("Atualizado")} ${relativo(PAINEL.dados.geradoEm)}` : "";
  const famSel = $("#pg-familia");
  if (famSel) {
    const atual = filtro.familia;
    famSel.replaceChildren(new Option("Todas as famílias", ""), new Option("Sem família", "-"));
    for (const f of PAINEL.dados.familias ?? []) famSel.append(new Option(`${f.nome} (${f.projetos.length})`, f.id));
    famSel.value = [...famSel.options].some((o) => o.value === atual) ? atual : "";
    filtro.familia = famSel.value;
  }
  renderGraficoResumo();
}

function filtrados() {
  const termo = filtro.busca.trim().toLowerCase();
  let list = (PAINEL.dados?.projetos ?? []).filter((p) => {
    if (p.naoProjeto) return filtro.naoProjetos;
    if (termo && !p.pasta.toLowerCase().includes(termo) && !p.host.toLowerCase().includes(termo)) return false;
    if (filtro.stack && !p.stack.includes(filtro.stack)) return false;
    const sujo = (p.git.alteracoes?.m ?? 0) + (p.git.alteracoes?.a ?? 0) + (p.git.alteracoes?.d ?? 0) + (p.git.alteracoes?.u ?? 0) > 0;
    if (filtro.git === "com" && !p.git.tem) return false;
    if (filtro.git === "sem" && p.git.tem) return false;
    if (filtro.git === "sujo" && !sujo) return false;
    if (filtro.atividade === "7" && !p.git.commits7d) return false;
    if (filtro.atividade === "30" && !p.git.commits30d) return false;
    if (filtro.atividade === "parado" && !p.parado90d) return false;
    if (filtro.familia === "-" && p.familia) return false;
    if (filtro.familia && filtro.familia !== "-" && p.familia !== filtro.familia) return false;
    return true;
  });
  // Recente pelo último commit (git); sem git, pela última modificação da pasta.
  const ult = (p) => p.git.ultimoCommit?.data ?? p.modificadoEm ?? 0;
  const por = {
    commit: (a, b) => ult(b) - ult(a) || a.pasta.localeCompare(b.pasta, idioma()),
    antigo: (a, b) => ult(a) - ult(b) || a.pasta.localeCompare(b.pasta, idioma()),
    nome: (a, b) => a.pasta.localeCompare(b.pasta, idioma(), { sensitivity: "base" }),
    "nome-desc": (a, b) => b.pasta.localeCompare(a.pasta, idioma(), { sensitivity: "base" }),
    commits30: (a, b) => b.git.commits30d - a.git.commits30d || ult(b) - ult(a),
    tamanho: (a, b) => b.tamanhoBytes - a.tamanhoBytes,
  }[filtro.ordem] ?? ((a, b) => ult(b) - ult(a));
  list.sort((a, b) => (a.naoProjeto - b.naoProjeto) || por(a, b));
  return list;
}

function pontoSujo(p) {
  const a = p.git.alteracoes ?? {};
  const n = (a.m ?? 0) + (a.a ?? 0) + (a.d ?? 0) + (a.u ?? 0);
  if (!n) return null;
  const s = el("span", "pp-sujo", "●");
  s.title = `${n} alteração(ões) não commitada(s)`;
  s.setAttribute("aria-label", s.title);
  return s;
}

function acoesRapidas(p) {
  const box = el("div", "pg-acoes");
  if (p.naoProjeto) {
    box.append(botao("Desmarcar", "secondary", () => marcarProjeto(p.pasta, true), "Voltar a tratar esta pasta como projeto"));
    return box;
  }
  if (p.url) box.append(botao("Abrir site", "secondary", () => abrirUrl(p.url), p.url));
  if (p.httpsUrl) box.append(botao("https", "link", () => abrirUrl(p.httpsUrl), p.httpsUrl));
  box.append(botao("VS Code", "link", () => abrirVsCode(p.pasta), "Abrir o projeto no VS Code"));
  // Na página web não dá para abrir o Explorer.
  if (!window.PAINEL_WEB) box.append(botao("Pasta", "link", () => abrirPasta(p.pasta), "Abrir a pasta no Explorer"), botaoIa(p.pasta));
  if (window.PAINEL_WEB) box.append(botaoNoApp(p.pasta));
  box.append(botao("Não é projeto", "link", () => marcarProjeto(p.pasta, false), "Esconder esta pasta do painel (dá para desfazer)"));
  return box;
}

/** Página web: abre o projeto no app pelo link jjphpmy:// (só navega). */
function botaoNoApp(pasta, aba = "", classe = "link") {
  const rotulo = aba === "ia" ? "Abrir a aba IA no JJPHPMY" : "Abrir no JJPHPMY";
  return botao(rotulo, classe, () => {
    window.location.href = `jjphpmy://projeto/${encodeURIComponent(pasta)}${aba ? `/${aba}` : ""}`;
  }, "Abre este projeto no aplicativo JJPHPMY");
}

function cartao(p) {
  const c = el("article", p.naoProjeto ? "pg-card nao-projeto" : "pg-card");
  c.tabIndex = 0;
  const titulo = el("h3");
  titulo.append(el("span", null, p.pasta));
  const sujo = pontoSujo(p);
  if (sujo) titulo.append(" ", sujo);
  const ia = !window.PAINEL_WEB && typeof seloIa === "function" ? seloIa(p.pasta) : null;
  if (ia) titulo.append(" ", ia);
  c.append(titulo);
  if (p.naoProjeto) {
    c.append(el("p", "hint", "Marcada como \"não é projeto\"."), acoesRapidas(p));
    return c;
  }
  if (p.host) c.append(el("div", "pg-host", p.host));
  const selos = el("div", "pp-selos");
  selos.append(...selosStack(p));
  const php = phpDoSite(p);
  if (php) selos.append(selo(php, "php-site"));
  if (p.banco) selos.append(selo(p.banco, "banco"));
  c.append(selos);
  const fam = familiaPorId(p.familia);
  if (fam || p.semelhantes?.length) {
    const rel = el("div", "pg-rel");
    if (fam) rel.append(selo(`${t("Família:")} ${fam.nome}`, "familia"));
    if (p.semelhantes?.length) {
      const nomes = p.semelhantes.slice(0, 3).map((s) => s.pasta).join(", ");
      const s = el("span", "hint", ` ${t("Semelhante a:")} ${nomes}${p.semelhantes.length > 3 ? ` ${t("e mais")} ${p.semelhantes.length - 3}` : ""}`);
      rel.append(s);
    }
    c.append(rel);
  }
  const g = el("div", "pg-git");
  if (p.git.tem) {
    const linha = el("div");
    linha.append(el("span", "pp-branch", p.git.branch ?? "(sem branch)"));
    if (p.git.ultimoCommit) {
      const m = el("span", "pg-msg", ` ${p.git.ultimoCommit.msg}`);
      m.title = `${p.git.ultimoCommit.msg}\n${p.git.ultimoCommit.autor} · ${dataHora(p.git.ultimoCommit.data)}`;
      linha.append(m);
    }
    g.append(linha);
    const info = [p.git.ultimoCommit ? relativo(p.git.ultimoCommit.data) : "sem commits", p.git.remoto].filter(Boolean);
    g.append(el("div", "hint", info.join(" · ")));
    if (p.git.semanas12?.length) g.append(sparkline(p.git.semanas12));
  } else {
    g.append(el("div", "hint", `Sem git · modificado ${relativo(p.modificadoEm)}`));
  }
  c.append(g, acoesRapidas(p));
  const abrir = () => abrirProjeto(p.pasta);
  c.addEventListener("click", abrir);
  c.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && e.target === c) abrir();
  });
  return c;
}

function tabelaLista(list) {
  const t = el("table", "pg-tabela");
  const head = el("tr");
  for (const h of ["Projeto", "Stack", "Branch", "Último commit", "30 dias", "Tamanho", ""]) head.append(el("th", null, h));
  t.append(head);
  for (const p of list) {
    const tr = el("tr", p.naoProjeto ? "nao-projeto" : "");
    const nome = el("td");
    nome.append(el("strong", null, p.pasta));
    const sujo = pontoSujo(p);
    if (sujo) nome.append(" ", sujo);
    const stack = el("td");
    stack.append(...(p.naoProjeto ? [] : selosStack(p)));
    const ult = p.git.ultimoCommit;
    const commit = el("td", "pg-msg", ult ? `${ult.msg} (${relativo(ult.data)})` : p.git.tem ? "sem commits" : "sem git");
    if (ult) commit.title = `${ult.autor} · ${dataHora(ult.data)}`;
    const acoes = el("td");
    acoes.append(acoesRapidas(p));
    tr.append(nome, stack, el("td", "pp-branch", p.git.branch ?? ""), commit, el("td", null, String(p.git.commits30d ?? 0)), el("td", null, tamanho(p.tamanhoBytes)), acoes);
    if (!p.naoProjeto) {
      tr.tabIndex = 0;
      tr.addEventListener("click", () => abrirProjeto(p.pasta));
      tr.addEventListener("keydown", (e) => e.key === "Enter" && e.target === tr && abrirProjeto(p.pasta));
    }
    t.append(tr);
  }
  return t;
}

function renderLista() {
  const box = $("#pg-lista");
  if (!box) return;
  const list = filtrados();
  if (!PAINEL.dados) {
    box.replaceChildren(el("p", "hint", "Analisando os projetos..."));
    return;
  }
  if (!list.length) {
    box.replaceChildren(el("p", "hint", "Nenhum projeto encontrado com esses filtros."));
    return;
  }
  if (PAINEL.visao === "lista") {
    box.replaceChildren(tabelaLista(list));
  } else if (filtro.agrupar) {
    // Um bloco por família (com os arquivos em comum) e, no fim, os sem família.
    box.replaceChildren();
    const grupos = new Map();
    for (const p of list) {
      const k = p.naoProjeto ? "~nao" : p.familia ?? "~sem";
      if (!grupos.has(k)) grupos.set(k, []);
      grupos.get(k).push(p);
    }
    const ordem = [...grupos.keys()].sort((a, b) => (a.startsWith("~") - b.startsWith("~")) || (familiaPorId(a)?.nome ?? a).localeCompare(familiaPorId(b)?.nome ?? b));
    for (const k of ordem) {
      const f = familiaPorId(k);
      const titulo = el("h3", "pg-grupo", f ? `${f.nome} (${grupos.get(k).length})` : k === "~nao" ? "Não são projetos" : "Sem família");
      box.append(titulo);
      if (f?.comuns?.length) box.append(el("p", "hint", `Em comum: ${f.comuns.slice(0, 5).join(", ")}`));
      const grade = el("div", "pg-grade");
      grade.append(...grupos.get(k).map(cartao));
      box.append(grade);
    }
  } else {
    const grade = el("div", "pg-grade");
    grade.append(...list.map(cartao));
    box.replaceChildren(grade);
  }
}

async function carregarGeral(forcar = false) {
  try {
    PAINEL.dados = await invoke(forcar ? "painel_rescan" : "painel_overview");
  } catch (err) {
    toast(err, true);
  }
  renderResumo();
  renderLista();
}

async function marcarProjeto(pasta, projeto) {
  try {
    PAINEL.dados = await invoke("painel_set_projeto", { pasta, projeto });
    toast(projeto ? `"${pasta}" voltou a ser projeto.` : `"${pasta}" não aparece mais no painel. Para desfazer, marque "Mostrar pastas que não são projeto" e clique em Desmarcar.`);
    renderResumo();
    renderLista();
  } catch (err) {
    toast(err, true);
  }
}

/* ---------- Painel do projeto ---------- */

async function abrirProjeto(pasta, aba = "resumo") {
  PAINEL.pasta = pasta;
  PAINEL.aba = aba;
  PAINEL.detalhe = null;
  $("#painel-geral").hidden = true;
  const box = $("#painel-projeto");
  box.hidden = false;
  box.replaceChildren(el("p", "hint", "Carregando..."));
  try {
    PAINEL.detalhe = await invoke("painel_project", { pasta });
  } catch (err) {
    toast(err, true);
    voltarGeral();
    return;
  }
  await renderProjeto();
}

function voltarGeral() {
  limparGraficos();
  PAINEL.pasta = null;
  PAINEL.detalhe = null;
  $("#painel-projeto").hidden = true;
  $("#painel-projeto").replaceChildren();
  $("#painel-geral").hidden = false;
  renderResumo();
  renderLista();
}

async function renderProjeto() {
  const d = PAINEL.detalhe;
  const p = d.projeto;
  const box = $("#painel-projeto");
  box.replaceChildren();

  const topo = el("div", "pp-topo");
  topo.append(botao("← Todos os projetos", "link", voltarGeral));
  const titulo = el("h2");
  titulo.append(el("span", null, p.pasta));
  const sujo = pontoSujo(p);
  if (sujo) titulo.append(" ", sujo);
  topo.append(titulo);

  const caminho = el("div", "pp-caminho");
  caminho.append(el("code", null, p.caminho.replaceAll("/", "\\")));
  caminho.append(botao("Copiar caminho", "link", () => copiar(p.caminho.replaceAll("/", "\\"), "Caminho copiado.")));
  topo.append(caminho);

  const links = el("div", "pp-links");
  if (p.url) links.append(botao(p.url, "link", () => abrirUrl(p.url)));
  if (p.httpsUrl) links.append(botao(p.httpsUrl, "link", () => abrirUrl(p.httpsUrl)));
  // PHP por site e Compartilhar: os mesmos controles da aba Configurações.
  if (p.host) {
    let shared = {};
    try {
      shared = await invoke("shared_sites");
    } catch {}
    links.append(siteTools({ host: p.host }, config.installed.filter((x) => x.id === "php"), shared[p.host]));
  }
  topo.append(links);

  const selos = el("div", "pp-selos");
  selos.append(...selosStack(p));
  const php = phpDoSite(p);
  if (php) selos.append(selo(php, "php-site"));
  if (p.banco) selos.append(selo(p.banco, "banco"));
  topo.append(selos);

  if (p.git.tem) {
    const g = p.git;
    const a = g.alteracoes ?? {};
    const partes = [`Branch ${g.branch ?? "(nenhuma)"}`];
    if (g.remoto) partes.push(g.remoto);
    if (g.upstream) partes.push(`↑${g.ahead} ↓${g.behind} em relação a ${g.upstream} (refs locais)`);
    const alt = [["M", a.m], ["A", a.a], ["D", a.d], ["?", a.u]].filter(([, n]) => n).map(([k, n]) => `${k} ${n}`);
    partes.push(alt.length ? `Alterações: ${alt.join(" · ")}` : "Sem alterações");
    topo.append(el("div", "hint", partes.join(" · ")));
  } else {
    topo.append(el("div", "hint", "Este projeto não usa git."));
  }
  const nativas = el("div", "inline-actions");
  nativas.append(botao("Abrir no VS Code", "secondary", () => abrirVsCode(p.pasta)));
  if (!window.PAINEL_WEB) nativas.append(botao("Abrir pasta", "secondary", () => abrirPasta(p.pasta)), botaoIa(p.pasta, "secondary"));
  else nativas.append(botaoNoApp(p.pasta, "", "secondary"), botaoNoApp(p.pasta, "ia", "secondary"));
  topo.append(nativas);
  topo.append(
    botao("Atualizar este projeto", "secondary", async (e) => {
      e.currentTarget.disabled = true;
      try {
        PAINEL.dados = await invoke("painel_rescan", { pasta: p.pasta });
        PAINEL.detalhe = await invoke("painel_project", { pasta: p.pasta });
        await renderProjeto();
      } catch (err) {
        toast(err, true);
        e.currentTarget.disabled = false;
      }
    }),
  );
  box.append(topo);

  const abas = el("div", "pp-abas");
  abas.setAttribute("role", "tablist");
  const conteudo = el("div", "pp-conteudo");
  conteudo.setAttribute("role", "tabpanel");
  for (const [id, nome] of [["resumo", "Resumo"], ["commits", "Commits"], ["graficos", "Gráficos"], ["arquivos", "Arquivos"], ["semelhantes", "Semelhantes"], ["ia", "IA"]]) {
    if ((id === "commits" || id === "graficos") && !p.git.tem) continue;
    if (id === "ia" && window.PAINEL_WEB) continue;
    // Classe própria (não "tab"): o showTab do main.js mexe em todas as ".tab".
    const b = botao(nome, "pp-aba", () => trocarAba(id));
    b.setAttribute("role", "tab");
    b.dataset.aba = id;
    abas.append(b);
  }
  box.append(abas, conteudo);
  trocarAba(PAINEL.aba);
}

function trocarAba(id, extra) {
  PAINEL.aba = id;
  for (const b of document.querySelectorAll("#painel-projeto .pp-abas .pp-aba")) {
    const ativa = b.dataset.aba === id;
    b.classList.toggle("active", ativa);
    b.setAttribute("aria-selected", String(ativa));
  }
  const box = $("#painel-projeto .pp-conteudo");
  limparGraficos();
  box.replaceChildren();
  if (id === "resumo") abaResumo(box);
  else if (id === "graficos") abaGraficos(box);
  else if (id === "semelhantes") abaSemelhantes(box, extra);
  else if (id === "commits") abaCommits(box);
  else if (id === "arquivos") abaArquivos(box, extra);
  else if (id === "ia") abaIa(box, extra);
}

/* ---------- Aba Resumo ---------- */

function abaResumo(box) {
  const d = PAINEL.detalhe;
  const p = d.projeto;
  const ficha = el("div", "pp-ficha");
  const linha = (rotulo, valor) => {
    const r = el("div");
    r.append(el("span", "hint", rotulo), el("strong", null, valor));
    ficha.append(r);
  };
  linha("Arquivos", `${p.arquivos.toLocaleString(idioma())}${p.truncado ? "+ (contagem parcial)" : ""}`);
  linha("Tamanho", `${tamanho(p.tamanhoBytes)} (sem vendor e node_modules)`);
  linha("Modificado", `${relativo(p.modificadoEm)} (${dataHora(p.modificadoEm)})`);
  if (p.git.tem) {
    linha("Commits", (p.git.totalCommits ?? 0).toLocaleString(idioma()));
    if (p.git.primeiroCommit) linha("Primeiro commit", dataHora(p.git.primeiroCommit));
  }
  box.append(ficha);

  // Linguagens por bytes: barra horizontal.
  const langs = p.linguagens ?? [];
  const total = langs.reduce((s, l) => s + l.bytes, 0);
  if (total) {
    const barra = el("div", "pp-langs");
    const legenda = el("div", "pp-langs-legenda");
    langs.forEach((l, i) => {
      const pct = (l.bytes / total) * 100;
      const parte = el("span", `cor${i % 8}`);
      parte.style.width = `${pct}%`;
      parte.title = `${l.nome}: ${pct.toFixed(1)}%`;
      barra.append(parte);
      const item = el("span");
      item.append(el("i", `cor${i % 8}`), ` ${l.nome} ${pct.toFixed(1)}%`);
      legenda.append(item);
    });
    box.append(el("h4", null, "Linguagens"), barra, legenda);
  }

  // Atalhos para a documentação do projeto (CLAUDE.md, docs/).
  const atalhos = el("div", "pp-atalhos");
  if (p.temClaudeMd) atalhos.append(botao("CLAUDE.md", "secondary", () => trocarAba("arquivos", "CLAUDE.md")));
  if (p.temDocs) atalhos.append(botao("docs/", "secondary", () => trocarAba("arquivos", "docs/")));
  if (atalhos.childElementCount) box.append(el("h4", null, "Documentação do projeto"), atalhos);

  for (const [titulo, mapa] of [["Dependências", d.deps], ["Scripts", d.scripts]]) {
    for (const [origem, itens] of Object.entries(mapa ?? {})) {
      const entradas = Object.entries(itens);
      if (!entradas.length) continue;
      box.append(el("h4", null, `${titulo} (${origem})`));
      const t = el("table", "pp-kv");
      for (const [k, v] of entradas) {
        const tr = el("tr");
        tr.append(el("td", null, k), el("td", null, v));
        t.append(tr);
      }
      box.append(t);
    }
  }

  const readme = el("div", "pp-readme");
  if (d.readme != null) {
    box.append(el("h4", null, d.readmeNome));
    renderReadme(readme, d.readme, d.readmeNome);
  } else {
    readme.append(el("p", "hint", "Este projeto não tem README."));
  }
  box.append(readme);
}

/** Junta um caminho relativo a uma pasta do projeto ("" = raiz), tratando ./ e ../ */
function juntar(base, rel) {
  const partes = base ? base.split("/") : [];
  for (const p of rel.split(/[?#]/)[0].split("/")) {
    if (!p || p === ".") continue;
    if (p === "..") partes.pop();
    else partes.push(decodeURIComponent(p));
  }
  return partes.join("/");
}

function renderReadme(box, texto, nome) {
  if (!/\.md$/i.test(nome)) {
    box.append(el("pre", "pp-texto", texto));
    return;
  }
  const html = window.marked.parse(texto, { gfm: true });
  box.innerHTML = window.DOMPurify.sanitize(html, { FORBID_TAGS: ["style", "form", "input", "button"] });
  const pasta = PAINEL.pasta;
  for (const a of box.querySelectorAll("a[href]")) {
    const href = a.getAttribute("href");
    a.rel = "noopener noreferrer";
    a.addEventListener("click", (e) => {
      e.preventDefault();
      if (/^(https?|mailto):/i.test(href)) abrirUrl(href);
      else if (href.startsWith("#")) box.querySelector(`[id="${CSS.escape(href.slice(1))}"]`)?.scrollIntoView();
      else if (!/^[a-z]+:/i.test(href)) trocarAba("arquivos", juntar("", href));
    });
  }
  // Imagens relativas vêm do próprio projeto, como data URL (até 2 MB).
  for (const img of box.querySelectorAll("img[src]")) {
    const src = img.getAttribute("src");
    if (/^[a-z]+:/i.test(src) || src.startsWith("//")) continue;
    img.removeAttribute("src");
    invoke("painel_file", { pasta, caminho: juntar("", src), revelar: false })
      .then((f) => {
        if (PAINEL.pasta === pasta && f.tipo === "imagem" && f.conteudo) img.src = f.conteudo;
      })
      .catch(() => {});
  }
  for (const code of box.querySelectorAll("pre code")) window.hljs?.highlightElement(code);
}

/* ---------- Aba Commits ---------- */

const commitsEstado = { branch: "", busca: "", autor: "", skip: 0 };

function abaCommits(box) {
  const d = PAINEL.detalhe;
  const filtros = el("div", "pp-filtros");
  const branch = el("select");
  for (const b of d.branches) branch.append(new Option(b, b));
  branch.value = d.projeto.git.branch && d.branches.includes(d.projeto.git.branch) ? d.projeto.git.branch : d.branches[0] ?? "";
  const busca = el("input");
  busca.type = "search";
  busca.placeholder = "Texto na mensagem";
  const autor = el("input");
  autor.type = "search";
  autor.placeholder = "Autor";
  const lista = el("div", "pp-commits");
  const mais = botao("Carregar mais", "secondary", () => carregar(false));
  mais.hidden = true;
  const carregar = async (novo) => {
    if (novo) {
      commitsEstado.skip = 0;
      lista.replaceChildren(el("p", "hint", "Carregando..."));
    }
    try {
      const page = await invoke("painel_commits", {
        pasta: PAINEL.pasta,
        branch: branch.value || null,
        skip: commitsEstado.skip,
        limite: 50,
        busca: busca.value || null,
        autor: autor.value || null,
      });
      if (novo) lista.replaceChildren();
      if (novo && !page.commits.length) lista.append(el("p", "hint", "Nenhum commit encontrado."));
      for (const c of page.commits) lista.append(linhaCommit(c));
      commitsEstado.skip += page.commits.length;
      mais.hidden = !page.temMais;
    } catch (err) {
      lista.replaceChildren(el("p", "error", String(err)));
    }
  };
  for (const input of [busca, autor]) input.addEventListener("keydown", (e) => e.key === "Enter" && carregar(true));
  branch.addEventListener("change", () => carregar(true));
  filtros.append(branch, busca, autor, botao("Filtrar", "secondary", () => carregar(true)));
  box.append(filtros, lista, mais);
  carregar(true);
}

function linhaCommit(c) {
  const item = el("div", "pp-commit");
  const cab = el("button", "pp-commit-cab");
  cab.type = "button";
  cab.append(el("code", null, c.curto), el("span", "pp-commit-msg", c.msg));
  const meta = el("span", "hint", `${c.autor || "(sem autor)"} · ${relativo(c.data)} · `);
  meta.title = dataHora(c.data);
  meta.append(el("span", "pp-mais", `+${c.mais}`), " ", el("span", "pp-menos", `−${c.menos}`), ` · ${c.arquivos} arquivo(s)`);
  cab.append(meta);
  const corpo = el("div", "pp-commit-corpo");
  corpo.hidden = true;
  cab.setAttribute("aria-expanded", "false");
  cab.addEventListener("click", async () => {
    corpo.hidden = !corpo.hidden;
    cab.setAttribute("aria-expanded", String(!corpo.hidden));
    if (corpo.hidden || corpo.childElementCount) return;
    corpo.append(el("p", "hint", "Carregando..."));
    try {
      const files = await invoke("painel_commit_files", { pasta: PAINEL.pasta, hash: c.hash });
      corpo.replaceChildren();
      const lista = el("ul", "pp-commit-arquivos");
      for (const f of files) {
        const li = el("li");
        const b = botao(f.antigo ? `${f.antigo} → ${f.caminho}` : f.caminho, "link", () => mostrarDiff(li, c.hash, f.caminho, false));
        li.append(el("span", `pp-status st-${f.status}`, f.status), " ", b);
        lista.append(li);
      }
      if (!files.length) corpo.append(el("p", "hint", "Commit sem arquivos alterados."));
      corpo.append(lista);
      if (!window.PAINEL_WEB) corpo.append(botao("Explicar este commit", "link", () => trocarAba("ia", { texto: `Explique o commit \`${c.curto}\` (\`${c.msg}\`): ` }), "Abre a aba IA com o commit citado (não envia)"));
    } catch (err) {
      corpo.replaceChildren(el("p", "error", String(err)));
    }
  });
  item.append(cab, corpo);
  return item;
}

async function mostrarDiff(li, hash, caminho, revelar) {
  li.querySelector(".pp-diff")?.remove();
  const box = el("div", "pp-diff");
  box.append(el("p", "hint", "Carregando..."));
  li.append(box);
  try {
    const d = await invoke("painel_commit_diff", { pasta: PAINEL.pasta, hash, caminho, revelar });
    box.replaceChildren();
    if (d.mascarado) {
      const aviso = el("div", "pp-aviso");
      aviso.append("Arquivo sensível: valores escondidos. ", botao("Mostrar valores", "link", () => mostrarDiff(li, hash, caminho, true)));
      box.append(aviso);
    }
    if (d.truncado) box.append(el("div", "pp-aviso", "Diff grande: mostrando só as primeiras 2.000 linhas."));
    const pre = el("pre");
    const code = el("code", "language-diff", d.texto || "(sem diferenças de texto: arquivo binário ou só mudança de permissão)");
    pre.append(code);
    box.append(pre);
    window.hljs?.highlightElement(code);
  } catch (err) {
    box.replaceChildren(el("p", "error", String(err)));
  }
}

/* ---------- Aba Arquivos ---------- */

function abaArquivos(box, abrir) {
  const lado = el("div", "pp-arvore-lado");
  const busca = el("input");
  busca.type = "search";
  busca.placeholder = "Buscar arquivo pelo nome";
  const ocultos = el("label", "check");
  const ocultosBox = el("input");
  ocultosBox.type = "checkbox";
  ocultosBox.checked = PAINEL.ocultos;
  ocultos.append(ocultosBox, " Mostrar ocultos (vendor, node_modules...)");
  const arvore = el("ul", "pp-arvore");
  const resultados = el("ul", "pp-resultados");
  resultados.hidden = true;
  lado.append(busca, ocultos, arvore, resultados);
  const visor = el("div", "pp-visor");
  visor.append(el("p", "hint", "Escolha um arquivo na árvore."));
  box.append(el("div", "pp-arquivos")); // contêiner com as duas colunas
  box.firstChild.append(lado, visor);

  const carregarPasta = async (ul, dir) => {
    ul.replaceChildren(el("li", "hint", "Carregando..."));
    try {
      const itens = await invoke("painel_tree", { pasta: PAINEL.pasta, dir });
      ul.replaceChildren();
      for (const it of itens) {
        if (it.oculto && !PAINEL.ocultos) continue;
        const caminho = dir ? `${dir}/${it.nome}` : it.nome;
        const li = el("li", [it.tipo, it.ignorado ? "ignorado" : "", it.oculto ? "oculto" : ""].join(" ").trim());
        const b = el("button", "pp-no");
        b.type = "button";
        b.append(el("span", "pp-icone", it.tipo === "pasta" ? "▸" : "·"), ` ${it.nome}`);
        if (it.tipo === "arquivo") b.title = `${tamanho(it.tamanho)} · ${dataHora(it.mtime)}${it.ignorado ? " · ignorado pelo .gitignore" : ""}`;
        li.append(b);
        if (it.tipo === "pasta") {
          const sub = el("ul");
          sub.hidden = true;
          li.append(sub);
          b.setAttribute("aria-expanded", "false");
          b.addEventListener("click", () => {
            sub.hidden = !sub.hidden;
            b.setAttribute("aria-expanded", String(!sub.hidden));
            b.querySelector(".pp-icone").textContent = sub.hidden ? "▸" : "▾";
            if (!sub.hidden && !sub.childElementCount) carregarPasta(sub, caminho);
          });
        } else {
          b.addEventListener("click", () => abrirArquivo(visor, caminho, false));
        }
        ul.append(li);
      }
      if (!ul.childElementCount) ul.append(el("li", "hint", "Pasta vazia."));
    } catch (err) {
      ul.replaceChildren(el("li", "error", String(err)));
    }
  };
  ocultosBox.addEventListener("change", () => {
    PAINEL.ocultos = ocultosBox.checked;
    carregarPasta(arvore, "");
  });
  let timer;
  busca.addEventListener("input", () => {
    clearTimeout(timer);
    timer = setTimeout(async () => {
      const termo = busca.value.trim();
      arvore.hidden = termo.length >= 2;
      resultados.hidden = termo.length < 2;
      if (termo.length < 2) return;
      try {
        const lista = await invoke("painel_find", { pasta: PAINEL.pasta, termo });
        resultados.replaceChildren();
        for (const c of lista) {
          const li = el("li");
          li.append(botao(c, "pp-no", () => abrirArquivo(visor, c, false)));
          resultados.append(li);
        }
        if (!lista.length) resultados.append(el("li", "hint", "Nenhum arquivo com esse nome."));
        if (lista.length >= 500) resultados.append(el("li", "hint", "Mostrando os primeiros 500."));
      } catch (err) {
        resultados.replaceChildren(el("li", "error", String(err)));
      }
    }, 300);
  });
  carregarPasta(arvore, "");
  if (abrir) {
    if (abrir.endsWith("/")) {
      busca.value = "";
      abrirArquivo(visor, null, false, abrir.slice(0, -1));
    } else {
      abrirArquivo(visor, abrir, false);
    }
  }
}

let quebraLinha = lerPref("painel.quebra", "0") === "1";

async function abrirArquivo(visor, caminho, revelar, pasta) {
  visor.replaceChildren(el("p", "hint", "Carregando..."));
  // Atalho para uma pasta (docs/): lista o conteúdo dela no visor.
  if (pasta) {
    try {
      const itens = await invoke("painel_tree", { pasta: PAINEL.pasta, dir: pasta });
      visor.replaceChildren(el("div", "pp-trilha", pasta.split("/").join(" / ")));
      const ul = el("ul", "pp-resultados");
      for (const it of itens.filter((x) => x.tipo === "arquivo")) {
        const c = `${pasta}/${it.nome}`;
        const li = el("li");
        li.append(botao(it.nome, "pp-no", () => abrirArquivo(visor, c, false)));
        ul.append(li);
      }
      visor.append(ul);
    } catch (err) {
      visor.replaceChildren(el("p", "error", String(err)));
    }
    return;
  }
  let f;
  try {
    f = await invoke("painel_file", { pasta: PAINEL.pasta, caminho, revelar });
  } catch (err) {
    visor.replaceChildren(el("p", "error", String(err)));
    return;
  }
  visor.replaceChildren();
  const barra = el("div", "pp-visor-barra");
  barra.append(el("span", "pp-trilha", caminho.split("/").join(" / ")));
  const acoes = el("span", "pp-visor-acoes");
  acoes.append(botao("Copiar caminho", "link", () => copiar(caminho, "Caminho copiado.")));
  acoes.append(botao("Abrir no VS Code", "link", () => abrirVsCode(PAINEL.pasta, caminho, 1)));
  if (!window.PAINEL_WEB) acoes.append(botao("Perguntar à IA", "link", () => trocarAba("ia", { texto: `Sobre o arquivo \`${caminho}\`: ` }), "Abre a aba IA com o arquivo citado (não envia)"));
  if (f.tipo === "texto" && f.conteudo != null) {
    acoes.append(
      botao(quebraLinha ? "Sem quebra de linha" : "Quebrar linhas", "link", () => {
        quebraLinha = !quebraLinha;
        gravarPref("painel.quebra", quebraLinha ? "1" : "0");
        abrirArquivo(visor, caminho, revelar);
      }),
      botao("Copiar conteúdo", "link", () => copiar(f.conteudo, "Conteúdo copiado.")),
    );
  }
  barra.append(acoes);
  visor.append(barra);

  if (f.mascarado) {
    const aviso = el("div", "pp-aviso");
    aviso.append("Arquivo sensível: os valores estão escondidos. ", botao("Mostrar valores", "link", () => abrirArquivo(visor, caminho, true)));
    visor.append(aviso);
  }
  if (f.truncado) visor.append(el("div", "pp-aviso", `Arquivo grande (${tamanho(f.tamanho)}): mostrando só o primeiro 1 MB.`));

  if (f.tipo === "imagem") {
    if (f.conteudo) {
      const img = el("img", "pp-imagem");
      img.src = f.conteudo; // sempre data URL de imagem, num <img> (SVG não executa script)
      img.alt = caminho;
      visor.append(img);
    } else {
      visor.append(el("p", "hint", `Imagem grande demais para mostrar (${tamanho(f.tamanho)}).`));
    }
    return;
  }
  if (f.tipo === "binario") {
    visor.append(el("p", "hint", `Arquivo binário, ${tamanho(f.tamanho)}.`));
    return;
  }
  const texto = f.conteudo ?? "";
  const codigo = el("div", quebraLinha ? "pp-codigo quebra" : "pp-codigo");
  if (!quebraLinha) {
    const linhas = texto.split("\n").length;
    codigo.append(el("pre", "pp-gutter", Array.from({ length: linhas }, (_, i) => i + 1).join("\n")));
  }
  const pre = el("pre");
  const code = el("code", `language-${f.linguagem}`, texto);
  pre.append(code);
  codigo.append(pre);
  visor.append(codigo);
  // Arquivos muito grandes ficam sem cores, para não travar a janela.
  if (texto.length <= 300_000 && f.linguagem !== "plaintext") window.hljs?.highlightElement(code);
}

/* ---------- Ações nativas ---------- */

async function abrirVsCode(pasta, caminho = null, linha = null) {
  try {
    toast(await invoke("painel_open_vscode", { pasta, caminho, linha }));
  } catch (err) {
    toast(err, true);
  }
}

function abrirPasta(pasta) {
  invoke("painel_open_folder", { pasta }).catch((err) => toast(err, true));
}

/* ---------- Integração com IA (nível 1, só no app) ---------- */

let IA = { clis: [] };

async function carregarIa(forcar = false) {
  try {
    IA = await invoke("painel_ia_clis", { forcar });
  } catch (err) {
    toast(err, true);
  }
  return IA;
}

/** Configurações → Integração com IA. */
async function renderIaConfig(forcar = false) {
  const ul = $("#ia-clis");
  if (!ul) return;
  ul.replaceChildren(el("li", "hint", "Procurando as CLIs de IA..."));
  await carregarIa(forcar);
  ul.replaceChildren();
  for (const c of IA.clis) {
    const li = el("li");
    li.append(el("strong", null, c.nome), " ");
    if (c.modo === "editor") li.append(selo(t("editor")), " ");
    if (c.instalada) {
      li.append(el("span", "status running", "instalada"), el("span", "hint", ` ${c.versao ?? ""}`));
      li.title = c.caminho ?? "";
    } else {
      li.append(el("span", "status stopped", "não instalada"));
    }
    if (c.personalizada) {
      li.append(
        " ",
        botao("Remover", "link danger", async () => {
          const lista = (config.iaPersonalizadas ?? []).filter((p) => p.id !== c.id);
          await salvarIaPersonalizadas(lista);
        }),
      );
    } else if (!c.instalada) {
      li.append(el("br"));
      // As CLIs que estão no catálogo instalam pela aba Pacotes (npm do JJPHPMY).
      // "Claude Code + Ollama" e "Codex + Ollama" só esperam o pacote Ollama.
      if (typeof catalog !== "undefined" && catalog?.packages?.some((p) => p.id === (c.pacote ?? c.id))) {
        li.append(botao("Instalar pela aba Pacotes", "secondary", () => showTab("pacotes")));
      } else if (c.instalar) {
        li.append(el("span", "hint", "Para instalar: "), el("code", null, c.instalar), botao("Copiar", "link", () => copiar(c.instalar, "Comando copiado.")));
      }
      li.append(botao(c.instalar ? "Documentação" : "Baixar no site oficial", "link", () => abrirUrl(c.docs)));
    }
    ul.append(li);
  }
}

async function salvarIaPersonalizadas(lista) {
  try {
    IA = await invoke("painel_ia_save_custom", { lista });
    config.iaPersonalizadas = lista;
    await renderIaConfig(false);
  } catch (err) {
    toast(err, true);
  }
}

function ligarIaConfig() {
  $("#btn-ia-detectar")?.addEventListener("click", () => renderIaConfig(true));
  $("#btn-ia-adicionar")?.addEventListener("click", async () => {
    const nome = $("#ia-nome").value.trim();
    const exe = $("#ia-exe").value.trim();
    if (!nome || !exe) return toast("Informe o nome e o executável.", true);
    const id = nome.toLowerCase().normalize("NFD").replace(/[\u0300-\u036f]/g, "").replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "") || "cli";
    const args = $("#ia-args").value.trim().split(/\s+/).filter(Boolean);
    const lista = [...(config.iaPersonalizadas ?? []).filter((p) => p.id !== id), { id, nome, exe, args }];
    await salvarIaPersonalizadas(lista);
    $("#ia-nome").value = $("#ia-exe").value = $("#ia-args").value = "";
  });
  document.querySelector('.tab[data-tab="configuracoes"]')?.addEventListener("click", () => {
    renderIaConfig(false);
    if (typeof renderOllama === "function") renderOllama();
  });
}

/** Menu "Abrir com IA ▾" (card e cabeçalho do projeto). */
function botaoIa(pasta, classe = "link") {
  const b = botao("Abrir com IA ▾", classe, async (e) => {
    document.querySelector(".ia-menu")?.remove();
    if (!IA.clis.length) await carregarIa(false);
    const menu = el("div", "ia-menu");
    menu.setAttribute("role", "menu");
    const item = (texto, cli, continuar, titulo) => {
      const i = botao(texto, "ia-item", async () => {
        menu.remove();
        try {
          toast(await invoke("painel_ia_open_terminal", { pasta, cliId: cli, continuar }));
        } catch (err) {
          toast(err, true);
        }
      }, titulo);
      i.setAttribute("role", "menuitem");
      menu.append(i);
    };
    const instaladas = IA.clis.filter((c) => c.instalada);
    for (const c of instaladas) {
      // Só o nome: abre continuando a última conversa da pasta, quando a CLI tem essa opção.
      item(c.modo === "editor" ? `${c.nome} (${t("editor")})` : c.nome, c.id, !!c.continuar, c.caminho);
    }
    if (!instaladas.length) menu.append(el("div", "hint ia-vazio", "Nenhuma CLI de IA encontrada. Veja Configurações → Integração com IA."));
    item("Terminal simples", "terminal", false, "Só o terminal na pasta do projeto");
    const r = e.currentTarget.getBoundingClientRect();
    menu.style.left = `${Math.min(r.left + window.scrollX, window.innerWidth - 300)}px`;
    menu.style.top = `${r.bottom + window.scrollY + 4}px`;
    document.body.append(menu);
    setTimeout(() => document.addEventListener("click", function fechar(ev) {
      if (!menu.contains(ev.target)) {
        menu.remove();
        document.removeEventListener("click", fechar);
      }
    }), 0);
  }, "Abrir uma CLI de IA (Claude Code, Codex...) no terminal, na pasta do projeto");
  b.setAttribute("aria-haspopup", "menu");
  return b;
}

/* ---------- Aba Semelhantes e famílias ---------- */

const NIVEIS = { origem: "Mesma origem", muito: "Muito semelhante", semelhante: "Semelhante" };

function familiaPorId(id) {
  return PAINEL.dados?.familias?.find((f) => f.id === id);
}

/** Grava as famílias manuais e atualiza o painel (sem varrer de novo). */
async function salvarFamilias(mudar) {
  try {
    const fam = await invoke("painel_families");
    mudar(fam);
    PAINEL.dados = await invoke("painel_save_families", { familias: fam });
    if (PAINEL.pasta) {
      PAINEL.detalhe.projeto = PAINEL.dados.projetos.find((p) => p.pasta === PAINEL.pasta) ?? PAINEL.detalhe.projeto;
      trocarAba("semelhantes");
    }
  } catch (err) {
    toast(err, true);
  }
}

function abaSemelhantes(box, comparar) {
  const p = PAINEL.detalhe.projeto;
  if (comparar) return abaComparar(box, comparar);

  // Família do projeto e ações manuais.
  const fam = familiaPorId(p.familia);
  const fbox = el("div", "pp-familia");
  if (fam) {
    const t = el("h4");
    t.append(el("span", null, fam.nome), " ", selo(fam.manual ? "manual" : "automática"));
    fbox.append(t, el("p", "hint", `Projetos: ${fam.projetos.join(", ")}`));
    if (fam.comuns?.length) fbox.append(el("p", "hint", `Arquivos em comum: ${fam.comuns.slice(0, 5).join(", ")}`));
    const acoes = el("div", "inline-actions");
    if (!window.PAINEL_WEB) acoes.append(
      botao("Renomear família", "secondary", async () => {
        const nome = (await pedirTexto("Novo nome da família:", fam.nome))?.trim();
        if (!nome) return;
        salvarFamilias((f) => {
          if (fam.manual) f.familias.find((x) => x.id === fam.id).nome = nome;
          else f.nomes[fam.id] = nome;
        });
      }),
      botao("Tirar este projeto da família", "link", () =>
        salvarFamilias((f) => {
          if (fam.manual) {
            const m = f.familias.find((x) => x.id === fam.id);
            m.projetos = m.projetos.filter((x) => x.toLowerCase() !== p.pasta.toLowerCase());
          } else if (!f.fora.includes(p.pasta)) {
            f.fora.push(p.pasta);
          }
        }),
      ),
    );
    if (fam.manual && !window.PAINEL_WEB) {
      acoes.append(
        botao("Excluir família", "link danger", async () => {
          if (await confirmar(`Excluir a família "${fam.nome}"? Os projetos continuam; só o agrupamento sai.`)) {
            salvarFamilias((f) => (f.familias = f.familias.filter((x) => x.id !== fam.id)));
          }
        }),
      );
    }
    fbox.append(acoes);
  } else {
    fbox.append(el("p", "hint", "Este projeto não está em nenhuma família."));
    const acoes = el("div", "inline-actions");
    if (!window.PAINEL_WEB) acoes.append(
      botao("Criar família com este projeto", "secondary", async () => {
        const nome = (await pedirTexto("Nome da nova família:"))?.trim();
        if (!nome) return;
        salvarFamilias((f) => {
          f.familias.push({ id: `m-${Date.now()}`, nome, projetos: [p.pasta] });
          f.fora = f.fora.filter((x) => x.toLowerCase() !== p.pasta.toLowerCase());
        });
      }),
    );
    const manuais = window.PAINEL_WEB ? [] : (PAINEL.dados?.familias ?? []).filter((f) => f.manual);
    if (manuais.length) {
      const sel = el("select");
      sel.append(new Option("Adicionar a uma família...", ""));
      for (const f of manuais) sel.append(new Option(f.nome, f.id));
      sel.addEventListener("change", () => {
        if (!sel.value) return;
        salvarFamilias((f) => {
          const m = f.familias.find((x) => x.id === sel.value);
          if (m && !m.projetos.includes(p.pasta)) m.projetos.push(p.pasta);
        });
      });
      acoes.append(sel);
    }
    const fora = el("span", "hint");
    acoes.append(fora);
    fbox.append(acoes);
  }
  box.append(el("h4", null, "Família"), fbox);

  box.append(el("h4", null, "Projetos semelhantes"));
  if (!p.semelhantes?.length) {
    box.append(el("p", "hint", "Nenhum projeto semelhante encontrado."));
    return;
  }
  for (const s of p.semelhantes) {
    const item = el("div", "pp-semelhante");
    const cab = el("div", "pp-semelhante-cab");
    const nome = botao(s.pasta, "link", () => abrirProjeto(s.pasta, "semelhantes"));
    cab.append(nome, el("strong", `pp-score nivel-${s.nivel}`, `${s.score}`), selo(NIVEIS[s.nivel] ?? s.nivel, `nivel-${s.nivel}`));
    const acoes = el("span", "pp-semelhante-acoes");
    acoes.append(botao("Comparar", "secondary", () => trocarAba("semelhantes", s.pasta)));
    if (!window.PAINEL_WEB) acoes.append(
      botao("Não são semelhantes", "link", async () => {
        if (await confirmar(`Marcar "${p.pasta}" e "${s.pasta}" como não semelhantes?`)) {
          salvarFamilias((f) => f.ignorados.push([p.pasta, s.pasta]));
        }
      }),
    );
    cab.append(acoes);
    item.append(cab, el("div", "hint", s.sinais.join(" · ")));
    if (s.amostra?.length) {
      const det = el("details");
      det.append(el("summary", null, `Arquivos idênticos (${s.amostra.length}${s.amostra.length >= 20 ? "+" : ""})`));
      const ul = el("ul", "pp-amostra");
      for (const a of s.amostra) ul.append(el("li", null, a));
      det.append(ul);
      item.append(det);
    }
    box.append(item);
  }
}

async function abaComparar(box, outro) {
  const p = PAINEL.detalhe.projeto;
  box.append(botao("← Voltar aos semelhantes", "link", () => trocarAba("semelhantes")));
  box.append(el("h4", null, `${p.pasta} × ${outro}`));
  const corpo = el("div");
  corpo.append(el("p", "hint", "Comparando..."));
  box.append(corpo);
  let c;
  try {
    c = await invoke("painel_compare", { a: p.pasta, b: outro });
  } catch (err) {
    corpo.replaceChildren(el("p", "error", String(err)));
    return;
  }
  corpo.replaceChildren();
  if (c.cortado) corpo.append(el("div", "pp-aviso", "Listas grandes: mostrando até 2.000 arquivos em cada uma."));
  const visor = el("div", "pp-diff");
  const colunas = el("div", "pp-comparar");
  const coluna = (titulo, lista, clicavel) => {
    const col = el("div", "pp-comparar-col");
    col.append(el("h4", null, `${titulo} (${lista.length})`));
    const ul = el("ul", "pp-resultados");
    for (const f of lista) {
      const li = el("li");
      li.append(clicavel ? botao(f, "pp-no", () => diffEntreProjetos(visor, p.pasta, outro, f)) : el("span", "pp-no", f));
      ul.append(li);
    }
    col.append(ul);
    return col;
  };
  colunas.append(
    coluna("Diferentes", c.diferentes, true),
    coluna("Idênticos", c.identicos, false),
    coluna(`Só em ${p.pasta}`, c.soA, false),
    coluna(`Só em ${outro}`, c.soB, false),
  );
  corpo.append(el("p", "hint", "Clique num arquivo da coluna Diferentes para ver as diferenças."), colunas, visor);
}

const MAX_DIFF = 5000;

/** Diff de linhas simples (prefixo e sufixo comuns + LCS no meio). */
function diffLinhas(a, b) {
  let ini = 0;
  while (ini < a.length && ini < b.length && a[ini] === b[ini]) ini++;
  let fa = a.length, fb = b.length;
  while (fa > ini && fb > ini && a[fa - 1] === b[fb - 1]) { fa--; fb--; }
  const x = a.slice(ini, fa), y = b.slice(ini, fb);
  const out = a.slice(0, ini).map((l) => [" ", l]);
  if (x.length * y.length > 4_000_000) {
    // Diferentes demais para alinhar: mostra tudo removido e depois tudo adicionado.
    out.push(...x.map((l) => ["-", l]), ...y.map((l) => ["+", l]));
  } else {
    const n = x.length, m = y.length;
    const t = new Uint32Array((n + 1) * (m + 1));
    for (let i = n - 1; i >= 0; i--)
      for (let j = m - 1; j >= 0; j--)
        t[i * (m + 1) + j] = x[i] === y[j] ? t[(i + 1) * (m + 1) + j + 1] + 1 : Math.max(t[(i + 1) * (m + 1) + j], t[i * (m + 1) + j + 1]);
    let i = 0, j = 0;
    while (i < n && j < m) {
      if (x[i] === y[j]) { out.push([" ", x[i]]); i++; j++; }
      else if (t[(i + 1) * (m + 1) + j] >= t[i * (m + 1) + j + 1]) out.push(["-", x[i++]]);
      else out.push(["+", y[j++]]);
    }
    while (i < n) out.push(["-", x[i++]]);
    while (j < m) out.push(["+", y[j++]]);
  }
  out.push(...a.slice(fa).map((l) => [" ", l]));
  return out;
}

async function diffEntreProjetos(visor, a, b, caminho) {
  visor.replaceChildren(el("p", "hint", "Carregando..."));
  try {
    const [fa, fb] = await Promise.all([
      invoke("painel_file", { pasta: a, caminho, revelar: false }),
      invoke("painel_file", { pasta: b, caminho, revelar: false }),
    ]);
    visor.replaceChildren(el("div", "pp-trilha", caminho));
    if (fa.tipo !== "texto" || fb.tipo !== "texto") {
      visor.append(el("p", "hint", `Arquivo não é texto (${tamanho(fa.tamanho)} × ${tamanho(fb.tamanho)}).`));
      return;
    }
    if (fa.mascarado || fb.mascarado) visor.append(el("div", "pp-aviso", "Arquivo sensível: valores escondidos nos dois lados."));
    const la = (fa.conteudo ?? "").split("\n"), lb = (fb.conteudo ?? "").split("\n");
    if (la.length > MAX_DIFF || lb.length > MAX_DIFF) visor.append(el("div", "pp-aviso", "Arquivo grande: comparando só as primeiras 5.000 linhas."));
    const linhas = diffLinhas(la.slice(0, MAX_DIFF), lb.slice(0, MAX_DIFF));
    // Só os trechos com diferença, com 3 linhas de contexto.
    const mostrar = new Set();
    linhas.forEach(([op], i) => {
      if (op !== " ") for (let k = i - 3; k <= i + 3; k++) mostrar.add(k);
    });
    const texto = [`--- ${a}/${caminho}`, `+++ ${b}/${caminho}`];
    let antes = -2;
    linhas.forEach(([op, l], i) => {
      if (!mostrar.has(i)) return;
      if (i !== antes + 1) texto.push(`@@ linha ${i + 1} @@`);
      texto.push(`${op}${l}`);
      antes = i;
    });
    if (!mostrar.size) texto.push("(conteúdo igual depois de normalizar as quebras de linha)");
    const pre = el("pre");
    const code = el("code", "language-diff", texto.join("\n"));
    pre.append(code);
    visor.append(pre);
    window.hljs?.highlightElement(code);
  } catch (err) {
    visor.replaceChildren(el("p", "error", String(err)));
  }
}

/* ---------- Gráficos (Chart.js) ---------- */

const PALETA = ["#2563eb", "#f59e0b", "#10b981", "#ef4444", "#8b5cf6", "#06b6d4", "#84cc16", "#64748b"];
/** Gráficos abertos: destruídos ao trocar de aba ou de projeto. */
let graficos = [];

function limparGraficos() {
  for (const g of graficos) g.destroy();
  graficos = [];
}

function corCss(nome) {
  return getComputedStyle(document.documentElement).getPropertyValue(nome).trim();
}

/** Cria um gráfico num quadro com título; as cores seguem o tema claro/escuro. */
function grafico(box, titulo, altura, cfg) {
  if (!window.Chart) return;
  Chart.defaults.color = corCss("--muted");
  Chart.defaults.borderColor = corCss("--border");
  Chart.defaults.font.family = getComputedStyle(document.body).fontFamily;
  const quadro = el("div", "pp-grafico");
  quadro.append(el("h4", null, titulo));
  const area = el("div", "pp-grafico-area");
  area.style.height = `${altura}px`;
  const canvas = el("canvas");
  canvas.setAttribute("role", "img");
  canvas.setAttribute("aria-label", titulo);
  area.append(canvas);
  quadro.append(area);
  box.append(quadro);
  cfg.options = { responsive: true, maintainAspectRatio: false, animation: false, locale: idioma(), ...cfg.options };
  graficos.push(new Chart(canvas, cfg));
}

const semLegenda = { plugins: { legend: { display: false } } };

/** "AAAA-MM" dos últimos 12 meses, do mais antigo ao atual. */
function ultimosMeses() {
  const hoje = new Date();
  return Array.from({ length: 12 }, (_, i) => {
    const d = new Date(hoje.getFullYear(), hoje.getMonth() - 11 + i, 1);
    return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}`;
  });
}

function nomeMes(chave) {
  const [a, m] = chave.split("-").map(Number);
  return new Date(a, m - 1, 1).toLocaleDateString(idioma(), { month: "short", year: "2-digit" });
}

function inicioSemana(i, total) {
  const d = new Date(Date.now() - (total - i) * 7 * 86400000);
  return d.toLocaleDateString(idioma(), { day: "2-digit", month: "2-digit" });
}

async function abaGraficos(box) {
  box.append(el("p", "hint", "Calculando as estatísticas dos últimos 12 meses..."));
  let st;
  try {
    st = await invoke("painel_stats", { pasta: PAINEL.pasta });
  } catch (err) {
    box.replaceChildren(el("p", "error", String(err)));
    return;
  }
  if (PAINEL.aba !== "graficos") return; // trocou de aba enquanto calculava
  box.replaceChildren();
  if (!st.commits) box.append(el("p", "hint", "Nenhum commit nos últimos 12 meses."));
  const grade = el("div", "pp-graficos");
  box.append(grade);

  grafico(grade, "Commits por semana (52 semanas)", 180, {
    type: "bar",
    data: { labels: st.semanas52.map((_, i) => inicioSemana(i, 52)), datasets: [{ label: t("Commits"), data: st.semanas52, backgroundColor: PALETA[0] }] },
    options: { ...semLegenda, scales: { x: { ticks: { maxTicksLimit: 13 } }, y: { beginAtZero: true, ticks: { precision: 0 } } } },
  });

  const meses = ultimosMeses();
  const porMes = Object.fromEntries(st.meses.map((m) => [m.mes, m]));
  grafico(grade, "Linhas adicionadas e removidas por mês", 180, {
    type: "bar",
    data: {
      labels: meses.map(nomeMes),
      datasets: [
        { label: t("Adicionadas"), data: meses.map((m) => porMes[m]?.mais ?? 0), backgroundColor: PALETA[2] },
        { label: t("Removidas"), data: meses.map((m) => -(porMes[m]?.menos ?? 0)), backgroundColor: PALETA[3] },
      ],
    },
    options: {
      scales: { x: { stacked: true }, y: { stacked: true, ticks: { callback: (v) => Math.abs(v).toLocaleString(idioma()) } } },
      plugins: { tooltip: { callbacks: { label: (c) => `${c.dataset.label}: ${Math.abs(c.raw).toLocaleString(idioma())}` } } },
    },
  });

  // Atividade por dia da semana e hora: tabela de calor em HTML.
  const calor = el("div", "pp-grafico");
  calor.append(el("h4", null, "Atividade por dia da semana e hora"));
  const max = Math.max(1, ...st.calor.flat());
  const t = el("table", "pp-calor");
  const cab = el("tr");
  cab.append(el("th"));
  for (let h = 0; h < 24; h++) cab.append(el("th", null, h % 3 ? "" : String(h)));
  t.append(cab);
  st.calor.forEach((linha, d) => {
    const tr = el("tr");
    // 1º de janeiro de 2024 foi uma segunda-feira.
    tr.append(el("th", null, new Date(2024, 0, 1 + d).toLocaleDateString(idioma(), { weekday: "short" })));
    linha.forEach((n, h) => {
      const td = el("td");
      td.style.background = n ? `rgba(37, 99, 235, ${0.15 + (0.85 * n) / max})` : "";
      td.title = `${n} commit(s) às ${h}h`;
      tr.append(td);
    });
    t.append(tr);
  });
  calor.append(t);
  grade.append(calor);

  const horizontal = (titulo, itens, cor, rotulo) => {
    if (!itens.length) return;
    grafico(grade, titulo, Math.max(120, itens.length * 24 + 30), {
      type: "bar",
      data: { labels: itens.map((i) => rotulo(i.nome)), datasets: [{ data: itens.map((i) => i.total), backgroundColor: cor }] },
      options: {
        indexAxis: "y",
        ...semLegenda,
        scales: { x: { beginAtZero: true, ticks: { precision: 0 } } },
        plugins: { legend: { display: false }, tooltip: { callbacks: { title: (c) => itens[c[0].dataIndex].nome } } },
      },
    });
  };
  horizontal("Commits por autor (top 10)", st.autores, PALETA[4], (n) => n);
  const langs = (PAINEL.detalhe.projeto.linguagens ?? []).map((l) => ({ nome: l.nome, total: Math.round(l.bytes / 1024) }));
  horizontal("Linguagens (KB)", langs, PALETA[1], (n) => n);
  horizontal("Arquivos mais alterados (12 meses)", st.arquivos, PALETA[5], (n) => (n.length > 42 ? `…${n.slice(-41)}` : n));
}

/** Sparkline das 12 semanas no card (SVG simples, sem Chart.js). */
function sparkline(valores) {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 96 20");
  svg.setAttribute("class", "pp-spark");
  const total = valores.reduce((s, v) => s + v, 0);
  svg.setAttribute("role", "img");
  svg.setAttribute("aria-label", `${total} commit(s) nas últimas 12 semanas`);
  const titulo = document.createElementNS(ns, "title");
  titulo.textContent = `Commits nas últimas 12 semanas: ${valores.join(", ")}`;
  svg.append(titulo);
  const max = Math.max(1, ...valores);
  valores.forEach((v, i) => {
    const r = document.createElementNS(ns, "rect");
    const h = v ? Math.max(2, (v / max) * 18) : 1;
    r.setAttribute("x", String(i * 8));
    r.setAttribute("y", String(20 - h));
    r.setAttribute("width", "6");
    r.setAttribute("height", String(h));
    r.setAttribute("class", v ? "on" : "off");
    svg.append(r);
  });
  return svg;
}

/** Gráfico do topo: commits por semana (12), empilhados pelos 5 projetos mais ativos. */
let graficoResumo = null;
function renderGraficoResumo() {
  const box = $("#pg-grafico");
  const semanas = PAINEL.dados?.resumo?.semanas ?? [];
  if (!box || !window.Chart || !semanas.length) return;
  const totais = {};
  for (const s of semanas) for (const [p, n] of Object.entries(s.porProjeto)) totais[p] = (totais[p] ?? 0) + n;
  const top = Object.entries(totais).sort((a, b) => b[1] - a[1]).slice(0, 5).map(([p]) => p);
  const datasets = top.map((p, i) => ({ label: p, data: semanas.map((s) => s.porProjeto[p] ?? 0), backgroundColor: PALETA[i] }));
  const outros = semanas.map((s) => Object.entries(s.porProjeto).filter(([p]) => !top.includes(p)).reduce((a, [, n]) => a + n, 0));
  if (outros.some(Boolean)) datasets.push({ label: t("Outros"), data: outros, backgroundColor: PALETA[7] });
  graficoResumo?.destroy();
  Chart.defaults.color = corCss("--muted");
  Chart.defaults.borderColor = corCss("--border");
  graficoResumo = new Chart(box.querySelector("canvas"), {
    type: "bar",
    data: { labels: semanas.map((s) => new Date(s.inicio * 1000).toLocaleDateString(idioma(), { day: "2-digit", month: "2-digit" })), datasets },
    options: {
      responsive: true,
      maintainAspectRatio: false,
      animation: false,
      locale: idioma(),
      scales: { x: { stacked: true }, y: { stacked: true, beginAtZero: true, ticks: { precision: 0 } } },
      plugins: { legend: { position: "right", labels: { boxWidth: 10 } } },
    },
  });
}

/* ---------- Ligação com a aba ---------- */

function abrirPainel() {
  if (!$("#painel-geral").childElementCount) montarGeral();
  if (PAINEL.pasta) return; // continua no projeto aberto
  if (typeof monitorAberto === "function" && monitorAberto()) return;
  renderLista();
  carregarGeral(false);
}

document.querySelector('.tab[data-tab="painel"]').addEventListener("click", abrirPainel);
if (!window.PAINEL_WEB) ligarIaConfig();

// Atalho "/": foca a busca do painel geral.
document.addEventListener("keydown", (e) => {
  if (e.key !== "/" || !$("#painel").classList.contains("active") || PAINEL.pasta) return;
  if (["INPUT", "TEXTAREA", "SELECT"].includes(document.activeElement?.tagName)) return;
  e.preventDefault();
  $("#pg-busca")?.focus();
});

// Deep link (só no app): abre o projeto pedido pela página web.
async function abrirLinkPendente() {
  if (window.PAINEL_WEB) return;
  let d = null;
  try {
    d = await invoke("deep_link_pendente");
  } catch {}
  if (!d) return;
  if (typeof fecharMonitor === "function") fecharMonitor();
  document.querySelector('.tab[data-tab="painel"]')?.click();
  abrirProjeto(d.pasta, d.aba);
}
if (!window.PAINEL_WEB) {
  listen("abrir-projeto", abrirLinkPendente);
  abrirLinkPendente();
}

listen("painel-progresso", (e) => {
  const { feitos, total } = e.payload;
  const p = $("#pg-progresso");
  if (p) p.textContent = feitos < total ? `Analisando ${feitos}/${total}...` : "";
});

listen("projects-changed", async () => {
  if (!$("#painel")?.classList.contains("active") || PAINEL.pasta) return;
  try {
    PAINEL.dados = await invoke("painel_overview");
    renderResumo();
    renderLista();
  } catch {}
});
