// Aba "IA" do painel do projeto e "Monitor de IA" (só no app; a página web
// não carrega este arquivo). Usa main.js ($, el, toast, invoke, listen) e
// painel.js (PAINEL, IA, botao, selo, copiar, abrirUrl, abrirProjeto...).
// Saída da IA em Markdown passa pelo DOMPurify; o resto vai por textContent.

const IAR = {
  ativas: [], // painel_ia_ativas
  modelos: null, // painel_ia_modelos
  anexados: new Set(), // runIds com canal ligado pelo Monitor
  ultimo: {}, // runId -> última ação ou texto (Monitor)
  timer: null, // tempos do Monitor (1 s)
  timerScan: null, // alterações dos projetos no Monitor (30 s)
  abertos: new Set(), // projetos com a lista de alterações aberta no Monitor
};

const MODOS = {
  planejar: "Planejar / somente leitura",
  editar: "Pode editar arquivos",
  comandos: "Pode editar e rodar comandos",
};
const STATUS_IA = { ok: "Concluído", erro: "Erro", parado: "Parado", tempo: "Tempo esgotado" };
// Arquivos de instrução que a própria CLI lê do projeto.
const INSTRUCOES = ["CLAUDE.md", "AGENTS.md", "GEMINI.md", ".cursorrules", ".windsurfrules"];
const RAMOS_BASE = new Set(["main", "master", "develop", "dev", "trunk", "homolog", "producao", "production", "staging"]);

function iaAtivaEm(pasta) {
  const k = pasta.toLowerCase();
  return IAR.ativas.find((a) => a.pasta.toLowerCase() === k);
}

/** Selo "IA trabalhando…" dos cards (null se não há execução no projeto). */
function seloIa(pasta) {
  const a = iaAtivaEm(pasta);
  if (!a) return null;
  const s = selo("IA trabalhando…", "ia-ativa");
  s.title = `${a.cli} · ${t(MODOS[a.modo] ?? a.modo)} · ${tf("desde {data}", { data: dataHora(a.inicio) })}`;
  return s;
}

async function atualizarAtivas() {
  try {
    IAR.ativas = await invoke("painel_ia_ativas");
  } catch {}
}

function duracao(ms) {
  const s = Math.round(ms / 1000);
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}min ${String(s % 60).padStart(2, "0")}s`;
  return `${Math.floor(m / 60)}h ${String(m % 60).padStart(2, "0")}min`;
}

function resumoFim(ev) {
  const partes = [tf("{status} em {tempo}", { status: t(STATUS_IA[ev.status] ?? ev.status), tempo: duracao(ev.duracaoMs) })];
  if (ev.custoUsd != null) partes.push(`US$ ${ev.custoUsd.toLocaleString(idioma(), { maximumFractionDigits: 4 })}`);
  if (ev.tokens != null) partes.push(`${ev.tokens.toLocaleString(idioma())} tokens`);
  partes.push(tf("{n} arquivo(s) alterado(s)", { n: ev.arquivos.length }));
  return partes.join(" · ");
}

/** Markdown da IA: marked + DOMPurify; links externos pelo navegador. */
function markdownIa(box, texto) {
  // Texto da IA pode vir de arquivo malicioso: sem imagem remota, formulário,
  // estilo nem mídia (a webview do app não pode navegar nem vazar dados).
  box.innerHTML = window.DOMPurify.sanitize(window.marked.parse(texto), {
    FORBID_TAGS: ["style", "form", "input", "button", "img", "iframe", "video", "audio", "source", "object", "embed", "link", "meta"],
    FORBID_ATTR: ["style"],
  });
  for (const a of box.querySelectorAll("a")) {
    const abrir = (e) => {
      e.preventDefault();
      const href = a.getAttribute("href") || "";
      if (e.type === "click" && /^https?:\/\//i.test(href)) abrirUrl(href);
    };
    a.addEventListener("click", abrir);
    a.addEventListener("auxclick", abrir);
  }
  for (const c of box.querySelectorAll("pre code")) window.hljs?.highlightElement(c);
}

/** Área de saída: recebe lotes de eventos e desenha cada um. */
function saidaIa(box, aoFim) {
  const textos = [];
  const add = (lote) => {
    const perto = box.scrollHeight - box.scrollTop - box.clientHeight < 60;
    for (const ev of lote) {
      if (ev.tipo === "texto") {
        textos.push(ev.texto);
        const d = el("div", "ia-texto");
        markdownIa(d, ev.texto);
        box.append(d);
      } else if (ev.tipo === "acao") {
        box.append(el("div", "ia-acao", ev.texto));
      } else if (ev.tipo === "erro") {
        box.append(el("div", "ia-erro", ev.texto));
      } else if (ev.tipo === "aviso") {
        box.append(el("div", "ia-aviso", ev.texto));
      } else if (ev.tipo === "fim") {
        box.append(el("div", `ia-fim st-${ev.status}`, resumoFim(ev)));
        aoFim?.(ev);
      }
    }
    if (perto) box.scrollTop = box.scrollHeight;
  };
  return { add, textos };
}

/* ---------- Diff lado a lado ou inline ---------- */

let modoDiff = lerPref("painel.diffModo", "lado");

/** Linhas de um diff unificado em pares [esquerda, direita] (ou cabeçalho de trecho). */
function paresDiff(texto) {
  const linhas = [];
  let a = 0;
  let b = 0;
  let del = [];
  let add = [];
  let emTrecho = false; // cabeçalhos (---, +++, diff...) só antes do primeiro @@
  const soltar = () => {
    for (let i = 0; i < Math.max(del.length, add.length); i++) linhas.push([del[i] ?? null, add[i] ?? null]);
    del = [];
    add = [];
  };
  for (const l of texto.split("\n")) {
    if (l.startsWith("@@")) {
      soltar();
      const m = /@@ -(\d+)(?:,\d+)? \+(\d+)/.exec(l);
      if (m) {
        a = Number(m[1]);
        b = Number(m[2]);
      }
      linhas.push({ trecho: l });
      emTrecho = true;
    } else if (l.startsWith("diff ")) {
      soltar();
      emTrecho = false;
    } else if (!emTrecho || l.startsWith("\\")) {
      continue;
    } else if (l.startsWith("-")) {
      del.push({ n: a++, t: l.slice(1) });
    } else if (l.startsWith("+")) {
      add.push({ n: b++, t: l.slice(1) });
    } else if (l.startsWith(" ")) {
      soltar();
      linhas.push([{ n: a++, t: l.slice(1) }, { n: b++, t: l.slice(1) }]);
    }
  }
  soltar();
  return linhas;
}

function tabelaLado(texto) {
  const tab = el("table", "ia-lado");
  // Larguras pelo colgroup: com table-layout fixed, a 1ª linha (cabeçalho do trecho, colspan 4) as dividiria igual.
  const cols = el("colgroup");
  for (const c of ["ia-col-n", "ia-col-t", "ia-col-n", "ia-col-t"]) cols.append(el("col", c));
  tab.append(cols);
  for (const par of paresDiff(texto)) {
    const tr = el("tr");
    if (!Array.isArray(par)) {
      const td = el("td", "ia-trecho", par.trecho);
      td.colSpan = 4;
      tr.append(td);
    } else {
      const [e, d] = par;
      const igual = e && d && e.t === d.t;
      tr.append(
        el("td", "ia-n", e ? String(e.n) : ""),
        el("td", e ? (igual ? "ia-c" : "ia-del") : "ia-vazio", e ? e.t : ""),
        el("td", "ia-n", d ? String(d.n) : ""),
        el("td", d ? (igual ? "ia-c" : "ia-add") : "ia-vazio", d ? d.t : ""),
      );
    }
    tab.append(tr);
  }
  return tab;
}

/** Bloco de diff com "Lado a lado / Inline", aviso de sensível e de corte. */
async function blocoDiff(box, carregar, revelar = false) {
  box.replaceChildren(el("p", "hint", "Carregando..."));
  let d;
  try {
    d = await carregar(revelar);
  } catch (err) {
    box.replaceChildren(el("p", "error", String(err)));
    return;
  }
  box.replaceChildren();
  const barra = el("div", "ia-diff-barra");
  for (const [m, nome] of [["lado", "Lado a lado"], ["inline", "Inline"]]) {
    const b = botao(nome, m === modoDiff ? "secondary ativo" : "link", () => {
      modoDiff = m;
      gravarPref("painel.diffModo", m);
      desenhar();
    });
    b.dataset.modo = m; // compara pelo modo, não pelo texto (que o i18n traduz)
    barra.append(b);
  }
  box.append(barra);
  if (d.mascarado) {
    const aviso = el("div", "pp-aviso");
    aviso.append("Arquivo sensível: valores escondidos. ", botao("Mostrar valores", "link", () => blocoDiff(box, carregar, true)));
    box.append(aviso);
  }
  if (d.truncado) box.append(el("div", "pp-aviso", "Diff grande: mostrando só as primeiras 2.000 linhas."));
  const area = el("div", "ia-diff-area");
  box.append(area);
  const desenhar = () => {
    for (const b of barra.querySelectorAll("button")) b.className = b.dataset.modo === modoDiff ? "secondary ativo" : "link";
    area.replaceChildren();
    if (!d.texto) {
      area.append(el("p", "hint", "(sem diferenças de texto: arquivo binário ou só mudança de permissão)"));
    } else if (modoDiff === "lado") {
      area.append(tabelaLado(d.texto));
    } else {
      const pre = el("pre");
      const code = el("code", "language-diff", d.texto);
      pre.append(code);
      area.append(pre);
      window.hljs?.highlightElement(code);
    }
  };
  desenhar();
}

/**
 * Lista de arquivos alterados, cada um abrindo o diff. `opcoes.desfazer`
 * (caminhos ou null = tudo) aparece quando há ponto de restauração.
 */
function listaArquivosIa(box, arquivos, pasta, opcoes) {
  box.replaceChildren();
  if (!arquivos.length) {
    box.append(el("p", "hint", "Nenhum arquivo alterado."));
    return;
  }
  const barra = el("div", "inline-actions");
  barra.append(el("strong", null, tf("{n} arquivo(s)", { n: arquivos.length })));
  barra.append(botao("Abrir no VS Code", "link", () => abrirVsCode(pasta)));
  if (opcoes.desfazer) {
    barra.append(
      botao("Desfazer tudo", "link danger", async () => {
        const lista = arquivos.map((a) => `${a.status} ${a.caminho}`).join("\n");
        if (!(await confirmar(tf("Desfazer as alterações da IA nestes arquivos?\n\n{lista}\n\nArquivos criados pela IA serão apagados. Arquivos que mudaram depois desta execução não são tocados.", { lista })))) return;
        await opcoes.desfazer(null);
      }),
    );
  }
  box.append(barra);
  const ul = el("ul", "ia-arquivos");
  const LIMITE = 500;
  if (arquivos.length > LIMITE) box.append(el("p", "pp-aviso", tf("Mostrando {limite} de {total} arquivos (confira o .gitignore: pastas como node_modules não deveriam aparecer).", { limite: LIMITE, total: arquivos.length })));
  for (const a of arquivos.slice(0, LIMITE)) {
    const li = el("li");
    const diff = el("div", "ia-diff");
    diff.hidden = true;
    const nome = botao(a.caminho, "link", () => {
      diff.hidden = !diff.hidden;
      if (!diff.hidden && !diff.childElementCount) blocoDiff(diff, (revelar) => opcoes.diff(a.caminho, revelar));
    });
    const st = el("span", `pp-status st-${a.status === "?" ? "U" : a.status}`, a.status === "?" ? "N" : a.status);
    st.title = { "?": "novo (não versionado)", A: "criado", M: "modificado", D: "apagado" }[a.status] ?? a.status;
    li.append(st, " ", nome);
    if (opcoes.desfazer) {
      li.append(
        botao("Desfazer", "link danger", async () => {
          if (!(await confirmar(`${tf("Desfazer a alteração da IA em {caminho}?", { caminho: a.caminho })}${a.status === "A" ? `\n${t("O arquivo foi criado pela IA e será apagado.")}` : ""}`))) return;
          await opcoes.desfazer([a.caminho]);
        }),
      );
    }
    li.append(diff);
    ul.append(li);
  }
  box.append(ul);
}

/** Desfaz e avisa (mensagem de erro do Rust já diz o que não deu). */
async function desfazerIa(pasta, runId, caminhos) {
  try {
    const feitos = await invoke("painel_ia_desfazer", { pasta, runId, caminhos });
    toast(tf("Desfeito: {n} arquivo(s).", { n: feitos.length }));
    return true;
  } catch (err) {
    toast(err, true);
    return false;
  }
}

/* ---------- Aba IA do projeto ---------- */

async function carregarModelos() {
  if (IAR.modelos) return IAR.modelos;
  try {
    IAR.modelos = await invoke("painel_ia_modelos");
  } catch {
    IAR.modelos = [];
  }
  return IAR.modelos;
}

async function abaIa(box, extra) {
  const pasta = PAINEL.pasta;
  box.append(el("p", "hint", "Carregando..."));
  if (!IA.clis.length) await carregarIa(false);
  await Promise.all([carregarModelos(), atualizarAtivas()]);
  if (PAINEL.pasta !== pasta || PAINEL.aba !== "ia") return;
  box.replaceChildren();

  // Arquivos de instrução do projeto: a CLI também vai ler.
  try {
    const raiz = await invoke("painel_tree", { pasta, dir: "" });
    const achados = raiz.filter((x) => x.tipo === "arquivo" && INSTRUCOES.includes(x.nome)).map((x) => x.nome);
    if (achados.length) {
      const aviso = el("div", "ia-instrucoes");
      aviso.append("A IA também vai ler as instruções deste projeto: ");
      achados.forEach((n, i) => {
        if (i) aviso.append(", ");
        aviso.append(botao(n, "link", () => trocarAba("arquivos", n)));
      });
      box.append(aviso);
    }
  } catch {}

  const clis = IA.clis.filter((c) => c.instalada && c.modos?.length);
  const form = el("div", "ia-form");
  const saidaBox = el("div", "ia-saida");
  saidaBox.setAttribute("aria-live", "polite");
  const resultado = el("div", "ia-resultado");
  const histBox = el("div", "ia-historico");

  if (!clis.length) {
    form.append(el("p", "hint", "Nenhuma CLI de IA com modo automático instalada. Claude Code e Codex CLI funcionam aqui: instale pela aba Pacotes (Inteligência artificial) e faça o login nelas uma vez pelo \"Abrir com IA\"."));
    box.append(form);
  } else {
    const selCli = el("select");
    selCli.setAttribute("aria-label", "CLI de IA");
    // Só o número da versão: o --version de algumas CLIs repete o nome ("2.1.330 (Claude Code)").
    const numero = (v) => /\d+\.\d+(\.\d+)?/.exec(v ?? "")?.[0];
    // "Claude Code + Ollama" e "Codex + Ollama" aparecem uma vez por modelo local.
    await preencherClis(selCli, clis, {
      rotulo: (c) => (numero(c.versao) ? `${c.nome} ${numero(c.versao)}` : c.nome),
      preferido: lerPref("painel.iaCli", ""),
    });
    const cliAtual = () => separarCliOllama(selCli.value);
    const selModo = el("select");
    selModo.setAttribute("aria-label", "Modo");
    const montarModos = () => {
      const c = clis.find((x) => x.id === cliAtual().cliId);
      const atual = selModo.value;
      selModo.replaceChildren(...(c?.modos ?? []).map((m) => new Option(MODOS[m] ?? m, m)));
      if (c) selModo.value = c.modos.includes(atual) ? atual : c.modos.includes("planejar") ? "planejar" : c.modos[0];
    };
    montarModos();
    selCli.addEventListener("change", () => {
      gravarPref("painel.iaCli", selCli.value);
      montarModos();
    });
    const continuar = el("input");
    continuar.type = "checkbox";
    const lblCont = el("label", "ia-check");
    lblCont.append(continuar, " Continuar conversa anterior");
    lblCont.title = "Retoma a última conversa desta CLI neste projeto";

    const area = el("textarea", "ia-orientacao");
    area.rows = 5;
    area.placeholder = "Orientação para a IA (Ctrl+Enter envia)";
    area.setAttribute("aria-label", "Orientação para a IA");
    if (extra?.texto) area.value = extra.texto;

    // Modelos de orientação (valem para todos os projetos).
    const selModelo = el("select");
    selModelo.setAttribute("aria-label", "Modelos de orientação");
    const montarModelos = () => {
      selModelo.replaceChildren(new Option("Modelos de orientação…", ""), ...IAR.modelos.map((m, i) => new Option(m.nome, String(i))));
    };
    montarModelos();
    selModelo.addEventListener("change", () => {
      const m = IAR.modelos[Number(selModelo.value)];
      if (m) area.value = m.texto;
      area.focus();
    });
    const salvarModelos = async (lista) => {
      try {
        IAR.modelos = await invoke("painel_ia_save_modelos", { lista });
        montarModelos();
        return true;
      } catch (err) {
        toast(err, true);
        return false;
      }
    };
    const salvarModelo = botao("Salvar como modelo", "link", async () => {
      if (!area.value.trim()) return toast("Escreva a orientação primeiro.", true);
      const nome = await pedirTexto("Nome do modelo:", area.value.trim().split("\n")[0].slice(0, 60));
      if (!nome?.trim()) return;
      const lista = IAR.modelos.filter((m) => m.nome !== nome.trim()).concat({ nome: nome.trim(), texto: area.value });
      if (await salvarModelos(lista)) toast("Modelo salvo.");
    });
    const excluirModelo = botao("Excluir modelo", "link danger", async () => {
      const i = Number(selModelo.value);
      if (selModelo.value === "" || !(await confirmar(tf('Excluir o modelo "{nome}"?', { nome: IAR.modelos[i].nome })))) return;
      await salvarModelos(IAR.modelos.filter((_, j) => j !== i));
    });

    const enviar = botao("Enviar", "primary", () => enviarIa());
    const parar = botao("Parar", "secondary", async () => {
      const a = iaAtivaEm(pasta);
      if (!a) return;
      try {
        await invoke("painel_ia_stop", { runId: a.runId });
      } catch (err) {
        toast(err, true);
      }
    });
    parar.disabled = true;
    area.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && e.ctrlKey) {
        e.preventDefault();
        enviarIa();
      }
    });

    const linha1 = el("div", "ia-linha");
    linha1.append(selCli, selModo, lblCont);
    const linha2 = el("div", "ia-linha");
    linha2.append(selModelo, salvarModelo, excluirModelo);
    const linha3 = el("div", "ia-linha");
    linha3.append(enviar, parar);
    form.append(linha1, area, linha2, linha3);
    box.append(form);

    const rodando = (sim) => {
      enviar.disabled = sim;
      parar.disabled = !sim;
      selCli.disabled = sim;
      selModo.disabled = sim;
    };

    // Liga a saída a uma execução (nova ou em andamento). O runId vem no "fim".
    // Se a aba foi trocada, a saída antiga não está mais na tela: ignora o canal.
    const ligar = () => {
      saidaBox.replaceChildren();
      resultado.replaceChildren();
      const s = saidaIa(saidaBox, (fim) => {
        rodando(false);
        mostrarResultado(pasta, fim.runId, fim, s.textos, resultado);
        carregarHistorico();
      });
      const canal = new window.__TAURI__.core.Channel();
      canal.onmessage = (lote) => {
        if (saidaBox.isConnected) s.add(lote);
      };
      return canal;
    };

    async function enviarIa() {
      if (enviar.disabled) return; // Ctrl+Enter com uma execução rodando
      const orientacao = area.value.trim();
      if (!orientacao) return toast("Escreva a orientação para a IA.", true);
      if (!selCli.value) return toast(t("Baixe um modelo em Configurações → Ollama (modelos locais)."), true);
      let conf = null;
      try {
        conf = await invoke("painel_ia_confirmacao", { pasta, modo: selModo.value });
      } catch (err) {
        return toast(err, true);
      }
      if (conf && !(await confirmar(`${conf}\n\nEnviar a orientação?`))) return;
      if (enviar.disabled) return;
      rodando(true);
      try {
        const canal = ligar();
        const runId = await invoke("painel_ia_run", {
          pasta,
          cliId: cliAtual().cliId,
          modo: selModo.value,
          orientacao: area.value,
          continuar: continuar.checked,
          confirmado: Boolean(conf),
          modelo: cliAtual().modelo,
          canal,
        });
        saidaBox.dataset.run = runId;
      } catch (err) {
        rodando(false);
        toast(err, true);
      }
    }

    // Execução em andamento neste projeto: reconecta e mostra o que já saiu.
    const ativa = iaAtivaEm(pasta);
    if (ativa) {
      rodando(true);
      const canal = ligar();
      invoke("painel_ia_attach", { runId: ativa.runId, canal }).catch((err) => toast(err, true));
    }
  }

  box.append(saidaBox, resultado);
  box.append(el("h4", null, "Histórico deste projeto"), histBox);

  async function carregarHistorico() {
    let h = [];
    try {
      h = await invoke("painel_ia_historico", { pasta });
    } catch (err) {
      histBox.replaceChildren(el("p", "error", String(err)));
      return;
    }
    histBox.replaceChildren();
    if (!h.length) {
      histBox.append(el("p", "hint", "Nenhuma execução ainda. O histórico fica no JJPHPMY, fora da pasta do projeto."));
      return;
    }
    const tab = el("table", "pg-tabela ia-hist");
    const cab = el("tr");
    for (const c of ["Quando", "CLI", "Modo", "Orientação", "Status", "Arquivos"]) cab.append(el("th", null, c));
    tab.append(cab);
    for (const r of h) {
      const tr = el("tr");
      tr.tabIndex = 0;
      tr.append(
        el("td", null, dataHora(r.data)),
        el("td", null, r.cliNome || r.cli),
        el("td", null, MODOS[r.modo] ?? r.modo),
        el("td", "pg-msg", r.orientacao.split("\n")[0]),
        el("td", `st-${r.status}`, STATUS_IA[r.status] ?? r.status),
        el("td", null, String(r.arquivos.length)),
      );
      const abrir = () => reabrirExecucao(pasta, r, saidaBox, resultado);
      tr.addEventListener("click", abrir);
      tr.addEventListener("keydown", (e) => e.key === "Enter" && abrir());
      tab.append(tr);
    }
    histBox.append(tab);
  }
  carregarHistorico();
}

/** Resultado de uma execução: resumo, arquivos com diff e Desfazer, copiar resposta. */
function mostrarResultado(pasta, runId, fim, textos, box) {
  box.replaceChildren();
  const barra = el("div", "inline-actions");
  if (textos.length) barra.append(botao("Copiar resposta", "link", () => copiar(textos.join("\n\n"), "Resposta copiada.")));
  box.append(barra);
  const lista = el("div");
  box.append(lista);
  const comDesfazer = Boolean(runId) && fim.arquivos.length > 0;
  listaArquivosIa(lista, fim.arquivos, pasta, {
    diff: (caminho, revelar) => invoke("painel_ia_diff", { pasta, runId, caminho, revelar }),
    desfazer: comDesfazer
      ? async (caminhos) => {
          if (await desfazerIa(pasta, runId, caminhos)) box.append(el("p", "hint", "Alterações desfeitas. Confira no diff ou no VS Code."));
        }
      : null,
  });
}

/** Mostra uma execução do histórico (saída refeita do log). */
async function reabrirExecucao(pasta, reg, saidaBox, resultado) {
  saidaBox.replaceChildren(el("div", "ia-aviso", `${tf("Execução de {data}", { data: dataHora(reg.data) })} · ${reg.cliNome || reg.cli} · ${t(MODOS[reg.modo] ?? reg.modo)}`));
  const orient = el("pre", "ia-orientacao-lida", reg.orientacao);
  saidaBox.append(orient);
  resultado.replaceChildren();
  try {
    const ev = await invoke("painel_ia_eventos", { pasta, runId: reg.runId });
    const s = saidaIa(saidaBox, (fim) => mostrarResultado(pasta, reg.depois ? reg.runId : null, fim, s.textos, resultado));
    s.add(ev);
  } catch (err) {
    saidaBox.append(el("p", "error", String(err)));
  }
}

/* ---------- Limitações (botão no Monitor e nas Features) ---------- */

const LIMITACOES = [
  "Os pontos de restauração ficam numa pasta do JJPHPMY ligada ao caminho do projeto: se a pasta do projeto for renomeada ou movida, ou o histórico for reescrito (rebase, reset) e o git limpar os objetos antigos, o Desfazer das execuções antigas pode deixar de funcionar.",
  "A aba IA e as Features rodam com o Claude Code e o Codex CLI. Gemini, Copilot, Kilo, OpenCode, Kimi, Kiro, Cursor CLI, Aider e as CLIs que você cadastrar abrem só no terminal (\"Abrir com IA\"): os modos delas (só leitura, só editar) ainda não foram conferidos para rodar em segundo plano com segurança.",
  "Codex CLI: não tem o modo \"só editar\" (o sandbox de escrita dele também roda comandos) e não informa o custo, então o limite de custo não vale para ele.",
  "Arquivos ignorados pelo .gitignore (como .env, vendor/ e node_modules/) ficam fora do ponto de restauração: mudanças neles não podem ser desfeitas pelo JJPHPMY.",
  "Projeto sem git: a aba IA funciona com confirmação, mas sem Desfazer. As Features exigem git e a pasta sem alterações pendentes.",
  "O aviso de \"arquivo alterado fora da IA\" é por melhor esforço e só vale no modo \"só editar\": no modo com comandos, um comando pode mudar arquivos sem aparecer como edição.",
  "O push usa o acesso ao remoto que o git do seu computador já tem (Credential Manager); o JJPHPMY não pede nem guarda senha. Se o push pedir login, faça pelo terminal.",
  "Filtros do próprio projeto no git (como o Git LFS) rodam no ponto de restauração e no Desfazer, como aconteceria no git normal.",
  "Depois de aprovar os planos, editar o plano.md não muda um Build que já começou.",
  "Por segurança, a IA só roda pelo aplicativo: a página web em http://localhost só mostra os projetos e leva ao aplicativo.",
  "Custo e tokens são os que a própria CLI informa (preço de tabela); o custo real depende do seu plano na IA.",
  "Ollama (Claude Code + Ollama e Codex + Ollama): os modelos locais são mais fracos que os da nuvem, e nem todo modelo sabe usar ferramentas (ler e editar arquivos). Precisam de bastante memória: um modelo de 20 a 30 bilhões de parâmetros pede cerca de 16 a 24 GB de memória de vídeo ou RAM, e fica lento sem placa de vídeo. O custo aparece como zero.",
];

/** Janela com as limitações que ainda existem (traduzidas pelo t()). */
function abrirLimitacoes() {
  const d = el("dialog", "pedir-texto limitacoes");
  d.setAttribute("aria-label", t("Limitações da IA no JJPHPMY"));
  d.append(el("h3", null, t("Limitações da IA no JJPHPMY")));
  const ul = el("ul");
  for (const x of LIMITACOES) ul.append(el("li", null, t(x)));
  const acoes = el("div", "inline-actions");
  const fechar = botao("Fechar", "primary", () => d.close());
  fechar.autofocus = true; // foco no botão (não na lista, que ganhava moldura)
  acoes.append(fechar);
  d.append(ul, acoes);
  d.addEventListener("close", () => d.remove());
  document.body.append(d);
  d.showModal();
}

function botaoLimitacoes() {
  return botao("Limitações", "link", abrirLimitacoes, "O que ainda não é possível ou tem cuidado especial");
}

/* ---------- Monitor de IA ---------- */

function caixaMonitor() {
  let box = $("#painel-monitor");
  if (!box) {
    box = el("div");
    box.id = "painel-monitor";
    box.hidden = true;
    $("#painel").append(box);
  }
  return box;
}

function fecharMonitor() {
  clearInterval(IAR.timer);
  clearInterval(IAR.timerScan);
  IAR.timer = null;
  IAR.timerScan = null;
  const box = $("#painel-monitor");
  if (box) {
    box.hidden = true;
    box.replaceChildren();
  }
}

function monitorAberto() {
  const box = $("#painel-monitor");
  return Boolean(box && !box.hidden);
}

async function abrirMonitor() {
  limparGraficos();
  PAINEL.pasta = null;
  $("#painel-geral").hidden = true;
  $("#painel-projeto").hidden = true;
  $("#painel-projeto").replaceChildren();
  const box = caixaMonitor();
  box.hidden = false;
  await renderMonitor();
  if (!monitorAberto()) return; // voltou enquanto carregava
  clearInterval(IAR.timer);
  clearInterval(IAR.timerScan);
  // Tempos a cada segundo; alterações dos projetos a cada 30 s (varredura incremental).
  IAR.timer = setInterval(() => {
    if (monitorAberto() && $("#painel").classList.contains("active")) atualizarTempos();
  }, 1000);
  IAR.timerScan = setInterval(async () => {
    if (!monitorAberto() || !$("#painel").classList.contains("active")) return;
    try {
      PAINEL.dados = await invoke("painel_rescan", { pasta: null });
      if (monitorAberto()) renderBlocosAlteracoes();
    } catch {}
  }, 30000);
}

function voltarDoMonitor() {
  fecharMonitor();
  voltarGeral();
}

function atualizarTempos() {
  for (const e of document.querySelectorAll("#painel-monitor [data-inicio]")) {
    e.textContent = duracao(Date.now() - Number(e.dataset.inicio) * 1000);
  }
}

async function renderMonitor() {
  const box = caixaMonitor();
  await Promise.all([atualizarAtivas(), carregarIa(false)]);
  if (!PAINEL.dados) {
    try {
      PAINEL.dados = await invoke("painel_overview");
    } catch {}
  }
  box.replaceChildren();
  const topo = el("div", "pp-topo");
  topo.append(botao("← Todos os projetos", "link", voltarDoMonitor));
  const titulo = el("div", "ia-det-cab");
  titulo.append(el("h2", null, "Monitor de IA"), botaoLimitacoes());
  topo.append(titulo);
  topo.append(el("p", "hint", "Execuções de IA em andamento e recentes, e as alterações ainda não commitadas dos projetos (inclusive feitas por uma IA aberta no terminal). Atualiza sozinho."));
  box.append(topo);

  const orq = el("section", "ia-mon-secao");
  orq.id = "ia-mon-orq";
  const ativas = el("section", "ia-mon-secao");
  ativas.id = "ia-mon-ativas";
  const features = el("section", "ia-mon-secao");
  features.id = "ia-mon-features";
  const alteracoes = el("section", "ia-mon-secao");
  alteracoes.id = "ia-mon-alteracoes";
  const recentes = el("section", "ia-mon-secao");
  recentes.id = "ia-mon-recentes";
  const detalhe = el("section", "ia-mon-detalhe");
  detalhe.id = "ia-mon-detalhe";
  detalhe.hidden = true;
  box.append(orq, ativas, detalhe, features, alteracoes, recentes);
  if (typeof renderOrq === "function") renderOrq();
  renderAtivasMonitor();
  renderBlocosAlteracoes();
  renderRecentes();
}

function renderAtivasMonitor() {
  const box = $("#ia-mon-ativas");
  if (!box) return;
  box.replaceChildren(el("h3", null, tf("Em andamento ({n})", { n: IAR.ativas.length })));
  if (!IAR.ativas.length) {
    box.append(el("p", "hint", "Nenhuma IA trabalhando agora. Envie uma orientação pela aba IA de um projeto."));
    return;
  }
  const grade = el("div", "pg-grade");
  for (const a of IAR.ativas) {
    const c = el("article", "pg-card ia-mon-card");
    const t1 = el("h3");
    t1.append(el("span", null, a.pasta), " ", selo("IA trabalhando…", "ia-ativa"));
    c.append(t1);
    const nome = IA.clis.find((x) => x.id === a.cli)?.nome ?? a.cli;
    const info = el("div", "hint", `${nome} · ${MODOS[a.modo] ?? a.modo} · `);
    const tempo = el("span", null, duracao(Date.now() - a.inicio * 1000));
    tempo.dataset.inicio = a.inicio;
    info.append(tempo);
    c.append(info);
    const ultimo = el("div", "ia-mon-ultimo", IAR.ultimo[a.runId] ?? "Aguardando a primeira ação…");
    ultimo.dataset.run = a.runId;
    c.append(ultimo);
    const acoes = el("div", "pg-acoes");
    acoes.append(
      botao("Abrir", "secondary", () => {
        fecharMonitor();
        abrirProjeto(a.pasta, "ia");
      }),
      botao("Parar", "link danger", () => invoke("painel_ia_stop", { runId: a.runId }).catch((err) => toast(err, true))),
    );
    c.append(acoes);
    grade.append(c);
    // Uma ligação por execução: guarda a última ação para o card.
    if (!IAR.anexados.has(a.runId)) {
      IAR.anexados.add(a.runId);
      const canal = new window.__TAURI__.core.Channel();
      canal.onmessage = (lote) => {
        for (const ev of lote) {
          if (ev.tipo === "acao" || ev.tipo === "aviso") IAR.ultimo[a.runId] = ev.texto;
          else if (ev.tipo === "texto") IAR.ultimo[a.runId] = ev.texto.split("\n").find((l) => l.trim()) ?? "";
        }
        const alvo = document.querySelector(`#ia-mon-ativas .ia-mon-ultimo[data-run="${a.runId}"]`);
        if (alvo) alvo.textContent = IAR.ultimo[a.runId] ?? "";
      };
      invoke("painel_ia_attach", { runId: a.runId, canal }).catch(() => {});
    }
  }
  box.append(grade);
}

function renderBlocosAlteracoes() {
  const projetos = (PAINEL.dados?.projetos ?? []).filter((p) => !p.naoProjeto && p.git?.tem);
  const total = (p) => {
    const a = p.git.alteracoes ?? {};
    return (a.m ?? 0) + (a.a ?? 0) + (a.d ?? 0) + (a.u ?? 0);
  };

  // Features: o mesmo branch (fora main/develop...) em dois ou mais projetos.
  const fbox = $("#ia-mon-features");
  if (fbox) {
    const grupos = new Map();
    for (const p of projetos) {
      const b = p.git.branch;
      if (!b || RAMOS_BASE.has(b.toLowerCase())) continue;
      if (!grupos.has(b)) grupos.set(b, []);
      grupos.get(b).push(p);
    }
    const lista = [...grupos].filter(([, ps]) => ps.length > 1);
    fbox.replaceChildren(el("h3", null, "Features em vários projetos (mesmo branch)"));
    if (!lista.length) fbox.append(el("p", "hint", "Nenhum branch de feature aparece em mais de um projeto."));
    for (const [branch, ps] of lista) {
      const bloco = el("div", "ia-feature");
      const cab = el("div", "ia-feature-cab");
      cab.append(el("span", "pp-branch", branch), el("span", "hint", ` ${tf("{n} projetos · {m} alteração(ões) não commitada(s)", { n: ps.length, m: ps.reduce((s, p) => s + total(p), 0) })}`));
      bloco.append(cab);
      const linhas = el("div", "ia-feature-projetos");
      for (const p of ps) linhas.append(linhaAlteracao(p, total(p)));
      bloco.append(linhas);
      fbox.append(bloco);
    }
  }

  const abox = $("#ia-mon-alteracoes");
  if (abox) {
    const com = projetos.filter((p) => total(p) > 0).sort((a, b) => total(b) - total(a));
    abox.replaceChildren(el("h3", null, tf("Alterações não commitadas ({n} projeto(s))", { n: com.length })));
    if (!com.length) abox.append(el("p", "hint", "Todos os projetos com git estão limpos."));
    const linhas = el("div", "ia-feature-projetos");
    for (const p of com) linhas.append(linhaAlteracao(p, total(p)));
    abox.append(linhas);
  }
}

/** Linha de um projeto: branch, contagem, "Alterações" (lista + diff ao vivo). */
function linhaAlteracao(p, n) {
  const linha = el("div", "ia-alt");
  const cab = el("div", "ia-alt-cab");
  const nome = el("strong", null, p.pasta);
  const s = iaAtivaEm(p.pasta);
  cab.append(nome);
  if (s) cab.append(" ", selo("IA trabalhando…", "ia-ativa"));
  cab.append(" ", el("span", "pp-branch", p.git.branch ?? "(sem branch)"), " ", selo(n ? tf("{n} alteração(ões)", { n }) : t("limpo"), n ? "ia-sujo" : "ia-limpo"));
  const corpo = el("div", "ia-alt-corpo");
  corpo.hidden = true;
  // Fica aberta entre as atualizações do Monitor (a lista é recarregada).
  const carregar = async () => {
    corpo.hidden = false;
    corpo.replaceChildren(el("p", "hint", "Carregando..."));
    try {
      const arquivos = await invoke("painel_alteracoes", { pasta: p.pasta });
      listaArquivosIa(corpo, arquivos, p.pasta, {
        diff: (caminho, revelar) => invoke("painel_alteracao_diff", { pasta: p.pasta, caminho, revelar }),
        desfazer: null,
      });
    } catch (err) {
      corpo.replaceChildren(el("p", "error", String(err)));
    }
  };
  const ver = botao("Alterações", "link", () => {
    if (corpo.hidden) {
      IAR.abertos.add(p.pasta);
      carregar();
    } else {
      IAR.abertos.delete(p.pasta);
      corpo.hidden = true;
    }
  });
  if (IAR.abertos.has(p.pasta)) carregar();
  cab.append(ver, botao("VS Code", "link", () => abrirVsCode(p.pasta)), botao("Abrir", "link", () => {
    fecharMonitor();
    abrirProjeto(p.pasta);
  }));
  linha.append(cab, corpo);
  return linha;
}

async function renderRecentes() {
  const box = $("#ia-mon-recentes");
  if (!box) return;
  let lista = [];
  try {
    lista = await invoke("painel_ia_recentes", { limite: 40 });
  } catch (err) {
    box.replaceChildren(el("p", "error", String(err)));
    return;
  }
  box.replaceChildren(el("h3", null, "Execuções recentes"));
  if (!lista.length) {
    box.append(el("p", "hint", "Nenhuma execução registrada ainda."));
    return;
  }
  const tab = el("table", "pg-tabela ia-hist");
  const cab = el("tr");
  for (const c of ["Quando", "Projeto", "CLI", "Modo", "Status", "Duração", "Arquivos"]) cab.append(el("th", null, c));
  tab.append(cab);
  for (const r of lista) {
    const tr = el("tr");
    tr.tabIndex = 0;
    tr.append(
      el("td", null, dataHora(r.data)),
      el("td", null, r.pasta),
      el("td", null, r.cliNome || r.cli),
      el("td", null, MODOS[r.modo] ?? r.modo),
      el("td", `st-${r.status}`, STATUS_IA[r.status] ?? r.status),
      el("td", null, duracao(r.duracaoMs)),
      el("td", null, String(r.arquivos.length)),
    );
    const abrir = () => detalheExecucao(r);
    tr.addEventListener("click", abrir);
    tr.addEventListener("keydown", (e) => e.key === "Enter" && abrir());
    tab.append(tr);
  }
  box.append(tab);
}

/** Uma execução: Visão geral, Alterações, Eventos e Documentos. */
function detalheExecucao(r) {
  const box = $("#ia-mon-detalhe");
  box.hidden = false;
  box.replaceChildren();
  const cab = el("div", "ia-det-cab");
  cab.append(el("h3", null, `${r.pasta} · ${r.cliNome || r.cli}`), botao("Fechar", "link", () => {
    box.hidden = true;
    box.replaceChildren();
  }));
  box.append(cab);
  const abas = el("div", "pp-abas");
  abas.setAttribute("role", "tablist");
  const conteudo = el("div", "pp-conteudo");
  const md = r.arquivos.filter((a) => a.status !== "D" && /\.(md|markdown)$/i.test(a.caminho));
  const lista = [["geral", "Visão geral"], ["alteracoes", tf("Alterações ({n})", { n: r.arquivos.length })], ["eventos", "Eventos"], ["documentos", tf("Documentos ({n})", { n: md.length })]];
  const trocar = async (id) => {
    for (const b of abas.children) {
      b.classList.toggle("active", b.dataset.aba === id);
      b.setAttribute("aria-selected", String(b.dataset.aba === id));
    }
    conteudo.replaceChildren();
    if (id === "geral") {
      const ficha = el("div", "pp-ficha");
      const item = (rot, val) => {
        const d = el("div");
        d.append(el("span", "hint", rot), el("strong", null, val));
        ficha.append(d);
      };
      item("Quando", dataHora(r.data));
      item("Status", STATUS_IA[r.status] ?? r.status);
      item("Duração", duracao(r.duracaoMs));
      item("Modo", MODOS[r.modo] ?? r.modo);
      item("CLI", `${r.cliNome || r.cli}${r.versao ? ` (${r.versao})` : ""}`);
      if (r.custoUsd != null) item("Custo", `US$ ${r.custoUsd.toLocaleString(idioma(), { maximumFractionDigits: 4 })}`);
      if (r.tokens != null) item("Tokens", r.tokens.toLocaleString(idioma()));
      item("Ponto de restauração", r.depois ? "sim (dá para desfazer)" : r.antes ? "incompleto" : "não (só leitura ou sem git)");
      conteudo.append(ficha);
      if (r.fora?.length) conteudo.append(el("div", "pp-aviso", `${t("Mudaram durante a execução, mas a IA não os editou:")} ${r.fora.join(", ")}`));
      conteudo.append(el("h4", null, "Orientação"), el("pre", "ia-orientacao-lida", r.orientacao));
      const acoes = el("div", "inline-actions");
      acoes.append(botao("Abrir na aba IA do projeto", "secondary", () => {
        fecharMonitor();
        abrirProjeto(r.pasta, "ia");
      }));
      conteudo.append(acoes);
    } else if (id === "alteracoes") {
      listaArquivosIa(conteudo, r.arquivos.map((a) => ({ status: a.status, caminho: a.caminho })), r.pasta, {
        diff: (caminho, revelar) => invoke("painel_ia_diff", { pasta: r.pasta, runId: r.runId, caminho, revelar }),
        desfazer: r.depois ? async (caminhos) => desfazerIa(r.pasta, r.runId, caminhos) : null,
      });
    } else if (id === "eventos") {
      const s = el("div", "ia-saida ia-saida-livre");
      conteudo.append(s);
      try {
        saidaIa(s).add(await invoke("painel_ia_eventos", { pasta: r.pasta, runId: r.runId }));
      } catch (err) {
        s.append(el("p", "error", String(err)));
      }
    } else if (id === "documentos") {
      if (!md.length) {
        conteudo.append(el("p", "hint", "Nenhum documento Markdown alterado nesta execução."));
        return;
      }
      const grade = el("div", "ia-docs");
      const nav = el("div", "ia-docs-lista");
      const visor = el("div", "ia-docs-visor pp-readme");
      for (const a of md) {
        nav.append(botao(a.caminho, "pp-no", async () => {
          visor.replaceChildren(el("p", "hint", "Carregando..."));
          try {
            const f = await invoke("painel_file", { pasta: r.pasta, caminho: a.caminho, revelar: false });
            visor.replaceChildren(el("div", "pp-trilha", a.caminho));
            const corpo = el("div");
            markdownIa(corpo, f.conteudo ?? "");
            visor.append(corpo);
          } catch (err) {
            visor.replaceChildren(el("p", "error", String(err)));
          }
        }));
      }
      grade.append(nav, visor);
      conteudo.append(grade);
      nav.firstChild?.click();
    }
  };
  for (const [id, nome] of lista) {
    const b = botao(nome, "pp-aba", () => trocar(id));
    b.setAttribute("role", "tab");
    b.dataset.aba = id;
    abas.append(b);
  }
  box.append(abas, conteudo);
  trocar("geral");
  box.scrollIntoView({ behavior: "smooth", block: "start" });
}

/* ---------- Eventos do app ---------- */

listen("painel-ia", (e) => {
  IAR.ativas = e.payload ?? [];
  if (!$("#painel")?.classList.contains("active")) return;
  if (monitorAberto()) {
    renderAtivasMonitor();
    renderBlocosAlteracoes();
    renderRecentes();
  } else if (!PAINEL.pasta) {
    renderLista();
  }
});
atualizarAtivas();
