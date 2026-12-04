// Configurações → Ollama (modelos locais): estado do serviço, modelo usado pelo
// "Claude Code + Ollama" e "Codex + Ollama", e baixar ou remover modelos.

/** Idioma da interface para números (o da webview pode ser outro). */
const idiomaNumeros = () => config?.settings?.language || undefined;

function tamanhoGb(bytes) {
  return `${(bytes / 1e9).toLocaleString(idiomaNumeros(), { maximumFractionDigits: 1 })} GB`;
}

/** Grava só o modelo escolhido (fica fora do formulário de Configurações). */
async function salvarModeloOllama(nome) {
  const settings = { ...config.settings, ollamaModelo: nome };
  try {
    await invoke("save_settings", { settings });
    config.settings = settings;
    toast(nome ? tf("Modelo do Ollama: {nome}.", { nome }) : t("Nenhum modelo do Ollama escolhido."));
    if (typeof carregarIa === "function") carregarIa(false);
  } catch (err) {
    toast(err, true);
  }
}

async function renderOllama() {
  const status = $("#ollama-status");
  if (!status) return;
  const lista = $("#ollama-modelos");
  const select = $("#ollama-modelo");
  let estado;
  try {
    estado = await invoke("ollama_estado");
  } catch (err) {
    return toast(err, true);
  }
  status.replaceChildren();
  lista.replaceChildren();
  // Download começado antes de a tela recarregar: continua no app; aqui só o Cancelar.
  if (estado.baixando && !$("#btn-ollama-baixar").disabled) {
    $("#ollama-progresso-texto").textContent = t("Há um download de modelo em andamento.");
    $("#btn-ollama-cancelar").hidden = false;
  }
  const escolhido = config.settings.ollamaModelo ?? "";
  if (!estado.rodando) {
    if (!estado.instalado) {
      status.append(el("span", "status stopped", t("não instalado")), " ", botao(t("Instalar pela aba Pacotes"), "secondary", () => showTab("pacotes")));
    } else {
      status.append(
        el("span", "status stopped", t("parado")),
        " ",
        el("span", null, tf("Inicie o Ollama em Serviços e Portas (porta {porta}) para ver e baixar modelos.", { porta: estado.porta })),
        " ",
        botao(t("Abrir Serviços e Portas"), "secondary", () => showTab("servicos")),
      );
    }
    select.replaceChildren(new Option(escolhido || t("(nenhum)"), escolhido));
    select.disabled = true;
    return;
  }
  status.append(
    el("span", "status running", t("rodando")),
    " ",
    el("span", null, tf("Porta {porta}, contexto de {contexto} tokens.", { porta: estado.porta, contexto: estado.contexto.toLocaleString(idiomaNumeros()) })),
  );
  let modelos = [];
  try {
    modelos = await invoke("ollama_modelos");
  } catch (err) {
    toast(err, true);
  }
  select.disabled = false;
  select.replaceChildren(new Option(t("(nenhum)"), ""));
  for (const m of modelos) select.append(new Option(m.nome, m.nome));
  // Modelo escolhido que não está mais baixado: continua na lista, marcado.
  if (escolhido && !modelos.some((m) => m.nome === escolhido)) select.append(new Option(`${escolhido} — ${t("não baixado")}`, escolhido));
  select.value = escolhido;
  if (!modelos.length) lista.append(el("li", "hint", t("Nenhum modelo baixado ainda.")));
  for (const m of modelos) {
    const li = el("li");
    // Modelos ":cloud" rodam nos servidores do Ollama (precisam de login no ollama.com): não ocupam disco.
    const nuvem = m.nome.endsWith(":cloud") || m.nome.endsWith("-cloud");
    li.append(el("strong", null, m.nome), " ", el("span", "hint", [nuvem ? t("nuvem") : tamanhoGb(m.tamanho), m.parametros, m.quantizacao].filter(Boolean).join(" · ")));
    if (m.nome === escolhido) li.append(" ", selo(t("em uso")));
    li.append(
      " ",
      botao(t("Remover"), "link danger", async () => {
        if (!(await confirmar(tf("Remover o modelo {nome} do Ollama? Para usar de novo, será preciso baixar outra vez.", { nome: m.nome })))) return;
        try {
          await invoke("ollama_remover", { nome: m.nome });
          toast(tf("Modelo {nome} removido.", { nome: m.nome }));
        } catch (err) {
          toast(err, true);
        }
        renderOllama();
      }),
    );
    lista.append(li);
  }
}

async function baixarModeloOllama() {
  const nome = $("#ollama-nome").value.trim();
  if (!nome) return toast(t("Informe o nome do modelo (ex.: qwen3-coder:30b)."), true);
  const barra = $("#ollama-progresso");
  const texto = $("#ollama-progresso-texto");
  const baixar = $("#btn-ollama-baixar");
  const cancelar = $("#btn-ollama-cancelar");
  const canal = new window.__TAURI__.core.Channel();
  canal.onmessage = (p) => {
    if (p.total) {
      barra.max = p.total;
      barra.value = p.baixado ?? 0;
      texto.textContent = `${p.status} — ${tamanhoGb(p.baixado ?? 0)} / ${tamanhoGb(p.total)}`;
    } else {
      texto.textContent = p.status;
    }
  };
  barra.hidden = false;
  barra.removeAttribute("value");
  texto.textContent = tf("Baixando {nome}...", { nome });
  baixar.disabled = true;
  cancelar.hidden = false;
  try {
    await invoke("ollama_baixar", { nome, canal });
    texto.textContent = tf("Modelo {nome} baixado.", { nome });
    $("#ollama-nome").value = "";
    // Primeiro modelo baixado: já fica como o modelo em uso.
    if (!config.settings.ollamaModelo) await salvarModeloOllama(nome);
  } catch (err) {
    texto.textContent = String(err);
    toast(err, true);
  } finally {
    barra.hidden = true;
    baixar.disabled = false;
    cancelar.hidden = true;
    renderOllama();
  }
}

function ligarOllama() {
  $("#ollama-modelo")?.addEventListener("change", (e) => salvarModeloOllama(e.currentTarget.value));
  $("#btn-ollama-baixar")?.addEventListener("click", baixarModeloOllama);
  $("#btn-ollama-cancelar")?.addEventListener("click", () => invoke("ollama_cancelar").catch((err) => toast(err, true)));
  $("#btn-ollama-atualizar")?.addEventListener("click", renderOllama);
}

ligarOllama();
