// Orquestrador de IA no Monitor (docs/orquestrador.md): nova feature, lista,
// barra de fases, projetos × fases, alterações, eventos, documentos, aprovação
// e commit/push aprovados por projeto. Usa main.js, painel.js e painel-ia.js.

const ORQ = {
  lista: [],
  aberta: null, // id da feature aberta
  aba: "geral",
  projetoAlt: null, // projeto escolhido na aba Alterações
};

const FASES_ORQ = [
  ["contratos", "Contratos"],
  ["specs", "Specs"],
  ["planos", "Planos"],
  ["build", "Build"],
  ["review", "Review"],
  ["sync", "Sync"],
];
const ESTADOS_ORQ = { rodando: "Rodando", aguardando: "Aguardando você", pausada: "Pausada", cancelada: "Cancelada", concluida: "Concluída" };
const DOCS_ORQ = ["feature.md", "contratos.md", "spec.md", "plano.md", "review.md", "sync.md"];
const STATUS_TAREFA = { pendente: "pendente", rodando: "rodando", ok: "ok", erro: "erro" };

function agoraS() {
  return Math.floor(Date.now() / 1000);
}

function duracaoFase(t) {
  return duracao(((t.fim ?? agoraS()) - t.inicio) * 1000);
}

function totalFeature(f) {
  const fim = ["concluida", "cancelada"].includes(f.estado) ? Math.max(...f.tempos.map((t) => t.fim ?? t.inicio)) : agoraS();
  return duracao((fim - f.criada) * 1000);
}

async function carregarOrq() {
  try {
    ORQ.lista = await invoke("orq_lista");
  } catch (err) {
    toast(err, true);
  }
}

/** Seção do Monitor: lista de features e o detalhe da aberta. */
async function renderOrq() {
  const box = $("#ia-mon-orq");
  if (!box) return;
  await carregarOrq();
  if (!$("#ia-mon-orq")) return;
  box.replaceChildren();
  const cab = el("div", "ia-det-cab");
  const botoes = el("div", "inline-actions");
  botoes.append(botaoLimitacoes(), botao("Nova feature", "secondary", () => formNovaFeature(box)));
  cab.append(el("h3", null, "Features (orquestrador)"), botoes);
  box.append(cab);
  if (!ORQ.lista.length) {
    box.append(el("p", "hint", "Uma feature leva vários projetos pelas fases Contratos → Specs → Planos → Build → Review → Sync, com uma IA por projeto. Você aprova contratos, specs e planos, e o commit e o push de cada projeto no fim."));
  }
  const grade = el("div", "orq-lista");
  for (const f of ORQ.lista) {
    const c = el("button", `orq-item${ORQ.aberta === f.id ? " ativo" : ""}`);
    c.type = "button";
    const fase = FASES_ORQ.find(([id]) => id === f.fase)?.[1] ?? f.fase;
    c.append(el("strong", null, f.nome), " ", selo(ESTADOS_ORQ[f.estado] ?? f.estado, `orq-${f.estado}`));
    c.append(el("div", "hint", `${t(fase)} · ${tf("{n} projeto(s)", { n: f.projetos.length })} · ${totalFeature(f)}${f.custoUsd ? ` · US$ ${f.custoUsd.toFixed(2)}` : ""}`));
    c.addEventListener("click", () => {
      ORQ.aberta = f.id;
      ORQ.aba = "geral";
      renderOrq();
    });
    grade.append(c);
  }
  box.append(grade);
  const f = ORQ.lista.find((x) => x.id === ORQ.aberta);
  if (f) box.append(detalheFeature(f));
}

/* ---------- Nova feature ---------- */

// CLIs que conduzem features (modo planejar + edição); as outras só abrem no terminal.
const CLIS_ORQ = ["claude", "codex", "claude-ollama", "codex-ollama"];

async function formNovaFeature(box) {
  box.querySelector(".orq-form")?.remove();
  if (!IA.clis.length) await carregarIa(false);
  const form = el("div", "orq-form");
  const projetos = (PAINEL.dados?.projetos ?? []).filter((p) => !p.naoProjeto && p.git?.tem).sort((a, b) => a.pasta.localeCompare(b.pasta));
  const campo = (rotulo, input) => {
    const l = el("label", "stack orq-campo");
    l.append(el("span", null, rotulo), input);
    return l;
  };
  const nome = el("input");
  nome.type = "text";
  nome.maxLength = 80;
  nome.placeholder = "Ex.: Assign por estado do workflow";
  const pedido = el("textarea", "ia-orientacao");
  pedido.rows = 6;
  pedido.placeholder = "Descreva a feature: o que muda, para quem, regras e exemplos.";
  const lista = el("div", "orq-projetos");
  const principal = el("select");
  const marcados = () => [...lista.querySelectorAll("input:checked")].map((i) => i.value);
  const montarPrincipal = () => {
    const atual = principal.value;
    principal.replaceChildren(...marcados().map((p) => new Option(p, p)));
    if (marcados().includes(atual)) principal.value = atual;
  };
  for (const p of projetos) {
    const i = el("input");
    i.type = "checkbox";
    i.value = p.pasta;
    i.addEventListener("change", montarPrincipal);
    const l = el("label", "ia-check");
    const alt = p.git.alteracoes ?? {};
    const sujo = (alt.m ?? 0) + (alt.a ?? 0) + (alt.d ?? 0) + (alt.u ?? 0);
    l.append(i, ` ${p.pasta}`, el("span", "hint", ` ${p.git.branch ?? ""}${sujo ? ` · ${tf("{n} alteração(ões): faça commit antes", { n: sujo })}` : ""}`));
    lista.append(l);
  }
  if (!projetos.length) lista.append(el("p", "hint", "Nenhum projeto com git no painel."));
  // CLI: todas as instaladas; as que não conduzem features aparecem desativadas, com o motivo.
  const cli = el("select");
  const instaladas = IA.clis.filter((c) => c.instalada && c.modo !== "editor");
  for (const c of instaladas) {
    const pode = CLIS_ORQ.includes(c.id) && c.modos?.includes("planejar");
    const o = new Option(pode ? c.nome : `${c.nome} — ${t("só no terminal (Abrir com IA)")}`, c.id);
    o.disabled = !pode;
    cli.append(o);
  }
  const primeira = instaladas.find((c) => CLIS_ORQ.includes(c.id) && c.modos?.includes("planejar"));
  if (primeira) cli.value = lerPref("painel.orqCli", "") && instaladas.some((c) => c.id === lerPref("painel.orqCli", "") && CLIS_ORQ.includes(c.id)) ? lerPref("painel.orqCli", "") : primeira.id;
  const modo = el("select");
  const notaCli = el("p", "hint");
  const montarModos = () => {
    const c = IA.clis.find((x) => x.id === cli.value);
    const modos = c?.modos ?? [];
    const atual = modo.value;
    modo.replaceChildren();
    if (modos.includes("editar")) modo.append(new Option("Build pode editar arquivos", "editar"));
    if (modos.includes("comandos")) modo.append(new Option("Build pode editar e rodar comandos (testes)", "comandos"));
    if ([...modo.options].some((o) => o.value === atual)) modo.value = atual;
    notaCli.textContent = cli.value.startsWith("codex")
      ? t("Codex CLI: o Build só tem o modo \"editar e rodar comandos\" (o sandbox de escrita do Codex também roda comandos), e o Codex não informa o custo, então o limite de custo não vale para ele.")
      : t("Claude Code: os contratos leem os outros projetos pelo --add-dir.");
    // Variantes com Ollama: modelo local, custo zero.
    if (cli.value.endsWith("-ollama")) notaCli.textContent += " " + t("Com o Ollama, o modelo é o escolhido em Configurações e o custo é zero.");
  };
  cli.addEventListener("change", () => {
    gravarPref("painel.orqCli", cli.value);
    montarModos();
  });
  montarModos();
  const custo = el("input");
  custo.type = "number";
  custo.min = "0";
  custo.step = "0.5";
  custo.placeholder = "sem limite";
  const criar = botao("Criar e começar", "primary", async () => {
    const nova = {
      nome: nome.value.trim(),
      pedido: pedido.value.trim(),
      projetos: marcados(),
      principal: principal.value,
      cli: cli.value,
      modoBuild: modo.value,
      custoMax: custo.value ? Number(custo.value) : null,
      confirmado: false,
    };
    if (!nova.nome || !nova.pedido || !nova.projetos.length) return toast("Preencha o nome, o pedido e escolha os projetos.", true);
    if (!nova.cli || !CLIS_ORQ.includes(nova.cli)) return toast("Instale o Claude Code ou o Codex CLI pela aba Pacotes (Inteligência artificial).", true);
    const avisos = [
      tf("O JJPHPMY vai criar e trocar para o branch feature/… em {n} projeto(s) (só com a pasta limpa).", { n: nova.projetos.length }),
      t("As IAs leem os projetos e gravam os documentos em specs/{feature}/ de cada um."),
    ];
    if (nova.modoBuild === "comandos") avisos.push(t("No Build, a IA vai poder editar arquivos e rodar comandos (testes, artisan, npm)."));
    if (!(await confirmar(`${avisos.join("\n")}\n\n${t("Criar a feature?")}`))) return;
    nova.confirmado = true;
    criar.disabled = true;
    try {
      const f = await invoke("orq_criar", { nova });
      ORQ.aberta = f.id;
      ORQ.aba = "geral";
      toast(tf('Feature "{nome}" criada: começando os contratos.', { nome: f.nome }));
      renderOrq();
    } catch (err) {
      criar.disabled = false;
      toast(err, true);
    }
  });
  const cancelar = botao("Cancelar", "link", () => form.remove());
  form.append(
    el("h4", null, "Nova feature"),
    campo("Nome", nome),
    campo("Pedido", pedido),
    el("span", "orq-rotulo", "Projetos (com git e sem alterações pendentes)"),
    lista,
    campo("Projeto principal (onde os contratos são definidos)", principal),
    campo("CLI de IA que conduz a feature", cli),
    notaCli,
    campo("Modo do Build", modo),
    campo("Limite de custo (US$, opcional)", custo),
    el("p", "hint", primeira ? "O login na IA é o seu, feito uma vez pelo \"Abrir com IA\"." : "Nenhuma CLI que conduza features está instalada: instale o Claude Code ou o Codex CLI pela aba Pacotes (Inteligência artificial)."),
  );
  const acoes = el("div", "ia-linha");
  acoes.append(criar, cancelar);
  form.append(acoes);
  box.querySelector(".ia-det-cab").after(form);
  nome.focus();
}

/* ---------- Detalhe da feature ---------- */

function barraFases(f) {
  const barra = el("div", "orq-fases");
  const atual = FASES_ORQ.findIndex(([id]) => id === f.fase);
  FASES_ORQ.forEach(([id, nome], i) => {
    const t = [...f.tempos].reverse().find((x) => x.fase === id);
    let cls = "pendente";
    if (i < atual || (i === atual && f.estado === "concluida")) cls = "feita";
    else if (i === atual) cls = f.estado === "aguardando" ? "aguardando" : f.estado === "rodando" ? "atual" : "parada";
    const seg = el("div", `orq-fase ${cls}`);
    seg.append(el("div", "orq-fase-barra"));
    const rot = el("div", "orq-fase-rotulo");
    rot.append(el("strong", null, nome));
    if (t) {
      const d = el("span", "hint", ` ${duracaoFase(t)}`);
      if (!t.fim && f.estado === "rodando") d.dataset.desde = t.inicio;
      rot.append(d);
    }
    seg.append(rot);
    barra.append(seg);
  });
  return barra;
}

function seloTarefa(t) {
  if (!t) return el("span", "hint", "—");
  const s = el("span", `orq-t orq-t-${t.status}`, t.status === "ok" ? "✓" : STATUS_TAREFA[t.status] ?? t.status);
  if (t.erro) s.title = t.erro;
  return s;
}

function detalheFeature(f) {
  const box = el("div", "orq-detalhe");
  const cab = el("div", "orq-cab");
  const t1 = el("h3");
  t1.append(el("span", null, f.nome), " ", selo(ESTADOS_ORQ[f.estado] ?? f.estado, `orq-${f.estado}`));
  cab.append(t1);
  const info = [`branch feature/${f.id}`, `total ${totalFeature(f)}`];
  if (f.estado === "aguardando" && f.aguardandoDesde) info.push(tf("aguardando você há {tempo}", { tempo: duracao((agoraS() - f.aguardandoDesde) * 1000) }));
  if (f.custoUsd) info.push(f.custoMax ? tf("US$ {custo} de {max}", { custo: f.custoUsd.toFixed(2), max: f.custoMax.toFixed(2) }) : `US$ ${f.custoUsd.toFixed(2)}`);
  info.push(f.modoBuild === "comandos" ? "build edita e roda comandos" : "build só edita");
  cab.append(el("div", "hint", info.join(" · ")));
  box.append(cab, barraFases(f));
  if (f.aviso) box.append(el("div", "pp-aviso", f.aviso));
  if (f.estado === "aguardando" && f.fase === "planos") {
    box.append(el("p", "hint", tf('Você pode editar o specs/{id}/plano.md de cada projeto antes de aprovar: as fatias ("- S1: título") são lidas de novo na aprovação.', { id: f.id })));
  }

  const acoes = el("div", "inline-actions");
  const agir = (rotulo, cmd, cls = "secondary", aviso = null, extra = {}) =>
    botao(rotulo, cls, async (e) => {
      // Guarda o botão antes do await: depois dele, e.currentTarget é null.
      const b = e.currentTarget;
      if (aviso && !(await confirmar(aviso))) return;
      b.disabled = true;
      try {
        await invoke(cmd, { id: f.id, ...extra });
      } catch (err) {
        toast(err, true);
      }
      renderOrq();
    });
  if (f.estado === "aguardando") {
    const fase = FASES_ORQ.find(([id]) => id === f.fase)?.[1] ?? f.fase;
    // Aprovar os planos libera o Build: no modo "comandos", confirma mostrando as fatias (o plano vem da IA).
    const comandos = f.fase === "planos" && f.modoBuild === "comandos";
    const fatias = f.projetos.map((p) => `${p.pasta}: ${p.fatias.map((x) => `${x.id} ${x.titulo}`).join("; ") || "sem fatias"}`).join("\n");
    acoes.append(agir(tf("Aprovar {fase} e seguir", { fase: t(fase) }), "orq_aprovar", "primary",
      comandos ? tf("O Build vai editar arquivos e rodar comandos (testes, artisan, npm) nestes projetos, fatia por fatia:\n\n{fatias}\n\nAprovar os planos e começar o Build?", { fatias }) : null,
      { confirmado: comandos }));
  }
  acoes.append(botao("Limite de custo", "link", async () => {
    const v = await pedirTexto("Limite de custo da feature em US$ (vazio = sem limite):", f.custoMax ? String(f.custoMax) : "");
    if (v === null) return;
    const valor = v.trim() ? Number(v.replace(",", ".")) : null;
    if (valor !== null && !(valor > 0)) return toast("Use um número maior que zero.", true);
    try {
      await invoke("orq_custo_max", { id: f.id, valor });
    } catch (err) {
      toast(err, true);
    }
    renderOrq();
  }, "Muda o limite de custo (a feature pausa ao passar dele)"));
  if (f.estado === "rodando") acoes.append(agir("Pausar", "orq_pausar"));
  if (f.estado === "pausada") acoes.append(agir("Retomar", "orq_retomar", "primary"));
  if (!["concluida", "cancelada"].includes(f.estado)) acoes.append(agir("Cancelar feature", "orq_cancelar", "link danger", "Cancelar a feature? As execuções param; os arquivos ficam e cada execução continua com o Desfazer no histórico."));
  box.append(acoes);

  const abas = el("div", "pp-abas");
  abas.setAttribute("role", "tablist");
  const conteudo = el("div", "pp-conteudo");
  const trocar = (id) => {
    ORQ.aba = id;
    for (const b of abas.children) {
      b.classList.toggle("active", b.dataset.aba === id);
      b.setAttribute("aria-selected", String(b.dataset.aba === id));
    }
    conteudo.replaceChildren();
    if (id === "geral") abaGeralOrq(conteudo, f);
    else if (id === "alteracoes") abaAlteracoesOrq(conteudo, f);
    else if (id === "eventos") abaEventosOrq(conteudo, f);
    else abaDocumentosOrq(conteudo, f);
  };
  for (const [id, nome] of [["geral", "Visão geral"], ["alteracoes", "Alterações"], ["eventos", "Eventos"], ["documentos", "Documentos"]]) {
    const b = botao(nome, "pp-aba", () => trocar(id));
    b.setAttribute("role", "tab");
    b.dataset.aba = id;
    abas.append(b);
  }
  box.append(abas, conteudo);
  trocar(ORQ.aba);
  return box;
}

function abaGeralOrq(box, f) {
  const tab = el("table", "pg-tabela orq-tabela");
  const cab = el("tr");
  for (const c of ["Projeto", "Contratos", "Spec", "Plano", "Fatias", "Review", "Entrega", ""]) cab.append(el("th", null, c));
  tab.append(cab);
  const podeRefazer = ["aguardando", "pausada"].includes(f.estado);
  for (const p of f.projetos) {
    const tr = el("tr");
    const nome = el("td");
    nome.append(el("strong", null, p.pasta));
    if (p.principal) nome.append(" ", selo("principal"));
    nome.append(el("div", "pp-branch", p.branch));
    const feitas = p.fatias.filter((x) => x.tarefa.status === "ok").length;
    const fat = el("td");
    if (p.fatias.length) {
      const barra = el("div", "orq-fatias");
      for (const x of p.fatias) {
        const s = el("span", `orq-fatia orq-t-${x.tarefa.status}`);
        s.title = `${x.id}: ${x.titulo} (${x.tarefa.status})${x.tarefa.erro ? `\n${x.tarefa.erro}` : ""}`;
        barra.append(s);
      }
      fat.append(barra, el("span", "hint", ` ${feitas}/${p.fatias.length}`));
      const rodando = p.fatias.find((x) => x.tarefa.status === "rodando");
      if (rodando) fat.append(el("div", "hint", `${rodando.id}: ${rodando.titulo}`));
    } else fat.append(el("span", "hint", "—"));
    const ent = el("td");
    if (p.entrega.commit) ent.append(el("div", null, `commit ${p.entrega.commit.slice(0, 8)}`));
    if (p.entrega.push) ent.append(el("div", "hint", p.entrega.push));
    if (p.entrega.erro) ent.append(el("div", "error", p.entrega.erro));
    if (!ent.childElementCount) ent.append(el("span", "hint", "—"));
    const acoes = el("td", "orq-acoes");
    acoes.append(botao("VS Code", "link", () => abrirVsCode(p.pasta)));
    acoes.append(botao("Alterações", "link", () => {
      ORQ.projetoAlt = p.pasta;
      ORQ.aba = "alteracoes";
      renderOrq();
    }));
    if (podeRefazer && (f.fase === "build" ? p.fatias.some((x) => x.tarefa.status === "erro") : p.tarefas[f.fase])) {
      acoes.append(botao("Refazer", "link", async () => {
        const obs = await pedirTexto(tf("Refazer {fase} em {pasta}. Observação para a IA (opcional):", { fase: t(FASES_ORQ.find(([id]) => id === f.fase)?.[1] ?? f.fase), pasta: p.pasta }), "", true);
        if (obs === null) return;
        try {
          await invoke("orq_refazer", { id: f.id, pasta: p.pasta, observacao: obs });
        } catch (err) {
          toast(err, true);
        }
        renderOrq();
      }));
    }
    // "Corrigir com IA": depois da review, manda uma IA corrigir o review.md (e revisa de novo).
    const posReview = f.estado === "concluida" || (f.estado === "aguardando" && ["review", "sync"].includes(f.fase));
    if (posReview && p.tarefas.review?.status === "ok" && !iaAtivaEm(p.pasta)) {
      acoes.append(botao("Corrigir com IA", "link", async () => {
        const obs = await pedirTexto(tf("Corrigir em {pasta} o que a review apontou (specs/{id}/review.md). Observação para a IA (opcional):", { pasta: p.pasta, id: f.id }), "", true);
        if (obs === null) return;
        const modo = f.modoBuild === "comandos" ? "editar arquivos e rodar comandos" : "editar arquivos";
        if (!(await confirmar(tf("A IA vai {modo} em {pasta} para corrigir o review, e depois a review e o Sync rodam de novo. Cada execução tem Desfazer no histórico.\n\nCorrigir?", { modo: t(modo), pasta: p.pasta })))) return;
        try {
          await invoke("orq_corrigir", { id: f.id, pasta: p.pasta, observacao: obs });
        } catch (err) {
          toast(err, true);
        }
        renderOrq();
      }, "Uma IA corrige o que está no review.md; depois a review e o Sync rodam de novo"));
    }
    tr.append(nome, el("td", null, ""), el("td"), el("td"), fat, el("td"), ent, acoes);
    tr.children[1].append(seloTarefa(p.tarefas.contratos));
    tr.children[2].append(seloTarefa(p.tarefas.specs));
    tr.children[3].append(seloTarefa(p.tarefas.planos));
    tr.children[5].append(seloTarefa(p.tarefas.review));
    if (p.tarefas.correcao) {
      const c = p.tarefas.correcao;
      const s = el("div", `hint orq-t-${c.status}`, c.status === "ok" ? "corrigido" : c.status === "rodando" ? "corrigindo…" : c.status === "erro" ? "correção com erro" : "correção na fila");
      if (c.erro) s.title = c.erro;
      tr.children[5].append(s);
    }
    tab.append(tr);
    if (f.estado === "concluida") {
      const linha = el("tr", "orq-entrega");
      const td = el("td");
      td.colSpan = 8;
      td.append(formEntrega(f, p));
      linha.append(td);
      tab.append(linha);
    }
  }
  box.append(tab);
  box.append(el("h4", null, "Pedido"), el("pre", "ia-orientacao-lida", f.pedido));
}

/** Commit, Push e "Commit e push" de um projeto: cada um com o clique do usuário. */
function formEntrega(f, p) {
  const box = el("div", "orq-entrega-form");
  if (p.entrega.push) {
    box.append(el("span", "hint", tf("{pasta}: entregue ({push}).", { pasta: p.pasta, push: p.entrega.push })));
    return box;
  }
  const msg = el("textarea", "ia-orientacao");
  msg.rows = 4;
  msg.setAttribute("aria-label", `Mensagem do commit de ${p.pasta}`);
  invoke("orq_mensagem", { id: f.id, pasta: p.pasta }).then((m) => {
    if (!msg.value) msg.value = m;
  }).catch(() => {});
  const fazer = async (comando, args, rotulo) => {
    if (!(await confirmar(tf("{acao} em {pasta}?", { acao: rotulo, pasta: p.pasta })))) return;
    try {
      toast(await invoke(comando, args));
    } catch (err) {
      toast(err, true);
    }
    renderOrq();
  };
  const linha = el("div", "ia-linha");
  // Commit sempre disponível até o push: uma correção depois do commit gera alterações novas.
  const titulo = p.entrega.commit
    ? tf("{pasta}: commit {hash} feito. Se houver alterações novas (ex.: depois de uma correção), faça outro commit.", { pasta: p.pasta, hash: p.entrega.commit.slice(0, 8) })
    : tf("Commit de {pasta} (branch {branch})", { pasta: p.pasta, branch: p.branch });
  box.append(el("span", "orq-rotulo", titulo), msg);
  linha.append(
    botao("Commit", "secondary", () => fazer("orq_commit", { id: f.id, pasta: p.pasta, mensagem: msg.value, push: false }, t("Fazer o commit (git add -A + commit)"))),
    botao("Commit e push", p.entrega.commit ? "secondary" : "primary", () => fazer("orq_commit", { id: f.id, pasta: p.pasta, mensagem: msg.value, push: true }, tf("Fazer o commit e enviar para origin/{branch}", { branch: p.branch }))),
  );
  if (p.entrega.commit) linha.append(botao("Push", "primary", () => fazer("orq_push", { id: f.id, pasta: p.pasta }, tf("Enviar para origin/{branch}", { branch: p.branch }))));
  box.append(linha);
  return box;
}

async function abaAlteracoesOrq(box, f) {
  const nomes = f.projetos.map((p) => p.pasta);
  if (!nomes.includes(ORQ.projetoAlt)) ORQ.projetoAlt = nomes[0];
  const sub = el("div", "orq-subabas");
  const corpo = el("div");
  const carregar = async () => {
    for (const b of sub.children) b.className = b.dataset.pasta === ORQ.projetoAlt ? "secondary ativo" : "link";
    corpo.replaceChildren(el("p", "hint", "Carregando..."));
    const pasta = ORQ.projetoAlt;
    try {
      const arquivos = (await invoke("orq_alteracoes", { id: f.id, pasta })).filter((a) => !a.caminho.startsWith(`specs/${f.id}/`));
      corpo.replaceChildren(el("p", "hint", tf("Desde o commit base {hash} (commitado, alterado e novo; sem os documentos da feature).", { hash: f.projetos.find((p) => p.pasta === pasta).base.slice(0, 8) })));
      const lista = el("div");
      corpo.append(lista);
      listaArquivosIa(lista, arquivos, pasta, { diff: (caminho, revelar) => invoke("orq_diff", { id: f.id, pasta, caminho, revelar }), desfazer: null });
    } catch (err) {
      corpo.replaceChildren(el("p", "error", String(err)));
    }
  };
  for (const n of nomes) {
    const b = botao(n, "link", () => {
      ORQ.projetoAlt = n;
      carregar();
    });
    b.dataset.pasta = n;
    sub.append(b);
  }
  box.append(sub, corpo);
  carregar();
}

function abaEventosOrq(box, f) {
  const itens = [];
  for (const p of f.projetos) {
    for (const [fase, t] of Object.entries(p.tarefas)) {
      if (t?.runId) itens.push({ p, rotulo: fase === "correcao" ? "correção do review" : fase, t });
    }
    for (const x of p.fatias) if (x.tarefa.runId) itens.push({ p, rotulo: `build ${x.id}: ${x.titulo}`, t: x.tarefa });
  }
  itens.sort((a, b) => (a.t.inicio ?? 0) - (b.t.inicio ?? 0));
  if (!itens.length) {
    box.append(el("p", "hint", "Nenhuma execução ainda."));
    return;
  }
  for (const it of itens) {
    const linha = el("div", "orq-evento");
    const cab = el("button", "pp-commit-cab");
    cab.type = "button";
    const quando = it.t.inicio ? dataHora(it.t.inicio) : "";
    const dur = it.t.inicio ? duracao(((it.t.fim ?? agoraS()) - it.t.inicio) * 1000) : "";
    cab.append(seloTarefa(it.t), el("strong", null, ` ${it.p.pasta}`), el("span", null, ` · ${it.rotulo}`), el("span", "hint", ` · ${quando} · ${dur}`));
    const corpo = el("div", "ia-saida ia-saida-livre");
    corpo.hidden = true;
    cab.addEventListener("click", async () => {
      corpo.hidden = !corpo.hidden;
      if (corpo.hidden || corpo.childElementCount) return;
      if (it.t.status === "rodando") {
        const s = saidaIa(corpo);
        const canal = new window.__TAURI__.core.Channel();
        canal.onmessage = (lote) => corpo.isConnected && s.add(lote);
        invoke("painel_ia_attach", { runId: it.t.runId, canal }).catch((err) => corpo.append(el("p", "error", String(err))));
        return;
      }
      try {
        saidaIa(corpo).add(await invoke("painel_ia_eventos", { pasta: it.p.pasta, runId: it.t.runId }));
      } catch (err) {
        corpo.append(el("p", "error", String(err)));
      }
    });
    linha.append(cab, corpo);
    box.append(linha);
  }
}

function abaDocumentosOrq(box, f) {
  const grade = el("div", "ia-docs");
  const nav = el("div", "ia-docs-lista");
  const visor = el("div", "ia-docs-visor pp-readme");
  for (const p of f.projetos) {
    nav.append(el("div", "orq-rotulo", p.pasta));
    for (const d of DOCS_ORQ) {
      const caminho = `specs/${f.id}/${d}`;
      nav.append(botao(d, "pp-no", async () => {
        visor.replaceChildren(el("p", "hint", "Carregando..."));
        try {
          const arq = await invoke("painel_file", { pasta: p.pasta, caminho, revelar: false });
          visor.replaceChildren(el("div", "pp-trilha", `${p.pasta} / ${caminho}`));
          const corpo = el("div");
          markdownIa(corpo, arq.conteudo ?? "");
          visor.append(corpo);
        } catch {
          visor.replaceChildren(el("p", "hint", tf("{doc} ainda não existe em {pasta}.", { doc: d, pasta: p.pasta })));
        }
      }));
    }
  }
  grade.append(nav, visor);
  box.append(grade);
}

/* ---------- Atualização ao vivo ---------- */

listen("orquestrador", () => {
  if (typeof monitorAberto === "function" && monitorAberto() && $("#painel")?.classList.contains("active")) {
    // Não redesenha com um formulário aberto (o usuário pode estar digitando).
    if (document.querySelector("#ia-mon-orq .orq-form, #ia-mon-orq .orq-entrega-form textarea:focus")) return;
    renderOrq();
  }
});

// Tempos da fase atual a cada segundo (sem redesenhar).
setInterval(() => {
  for (const e of document.querySelectorAll("#ia-mon-orq [data-desde]")) {
    e.textContent = ` ${duracao((agoraS() - Number(e.dataset.desde)) * 1000)}`;
  }
}, 1000);
