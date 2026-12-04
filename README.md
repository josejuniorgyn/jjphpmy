<div align="center">

<img src="src-tauri/icons/128x128.png" alt="JJPHPMY" width="96">

# JJPHPMY

**Ambiente de desenvolvimento PHP para Windows: leve, rápido e sem complicação.**

Apache, Nginx, PHP, MySQL, PostgreSQL, phpMyAdmin, Node.js, Composer, Git e muito mais,
instalados com um clique, só o que você escolher.

[![Baixar para Windows](https://img.shields.io/badge/Baixar%20para%20Windows-2563eb?style=for-the-badge&logo=windows&logoColor=white)](https://github.com/josejuniorgyn/jjphpmy/releases/latest)

[![Versão](https://img.shields.io/github/v/release/josejuniorgyn/jjphpmy?label=vers%C3%A3o&color=2563eb)](https://github.com/josejuniorgyn/jjphpmy/releases/latest)
![Windows 10/11](https://img.shields.io/badge/Windows-10%20%7C%2011-0078d4)
![Instalador](https://img.shields.io/badge/instalador-~2,6%20MB-success)
![Sem administrador](https://img.shields.io/badge/n%C3%A3o%20pede-administrador-success)
[![Licença GPL-3.0](https://img.shields.io/badge/licen%C3%A7a-GPL--3.0-blue)](LICENSE)

</div>

---

## Por que usar o JJPHPMY?

- 🪶 **Leve de verdade:** o instalador tem cerca de 3 MB. Nada vem embutido: você instala só o que vai usar.
- ⚡ **Um clique para tudo:** escolha os programas, clique em **Instalar** e depois em **Iniciar tudo**.
- 🔒 **Downloads oficiais e verificados:** cada programa vem do site oficial do projeto, com conferência SHA-256 quando a fonte publica o hash.
- 🧩 **Dependências automáticas:** marcou o phpMyAdmin? PHP, MySQL e Apache são marcados sozinhos.
- 🌐 **Sites `.test` automáticos:** crie uma pasta em `www` e ela vira `http://nome-da-pasta.test`, inclusive com HTTPS.
- 📊 **Painel de Projetos:** todos os projetos de `www` num só lugar, com git, gráficos, arquivos e projetos semelhantes, também em `http://localhost`.
- 🤖 **IA no seu projeto:** instale Claude Code, Codex, Gemini e outras CLIs de IA pela aba Pacotes, abra qualquer projeto nelas com um clique, mande orientações pela aba IA (com diff e Desfazer) e acompanhe tudo no Monitor de IA, inclusive features em vários projetos ao mesmo tempo.
- 🛡️ **Não pede administrador** para instalar nem para usar (só o Windows pede permissão uma vez para atualizar o arquivo `hosts`).
- 🔄 **Atualiza sozinho** pelo GitHub, com assinatura digital.
- 🌍 **Em português do Brasil** e mais 8 idiomas: English, Español, Français, Deutsch, Italiano, 简体中文, 日本語 e Русский.

## O que você pode instalar

| Categoria | Programas |
|---|---|
| Servidores web | **Apache** (com PHP Thread Safe) e **Nginx** (com PHP-CGI) |
| Linguagens | **PHP** (do 7.4 ao mais novo, várias versões lado a lado), **Composer**, **WP-CLI**, **Node.js** (com rótulo LTS), **Python** |
| Bancos de dados | **MySQL**, **MariaDB**, **PostgreSQL**, **MongoDB**, **phpMyAdmin**, **Adminer** |
| Busca (opcional, pesado) | **OpenSearch** e **Elasticsearch** (para Magento), com memória limitada a 1 GB |
| Cache | **Redis**, **Memcached** |
| Inteligência artificial (CLIs) | **Claude Code**, **Codex CLI**, **GitHub Copilot CLI**, **Gemini CLI**, **Kilo CLI**, **OpenCode** e **Kimi Code CLI** (pelo npm, com o Node.js do JJPHPMY), e atalhos para as páginas oficiais do **Kiro CLI**, do **Cursor CLI** e do **Aider**; **Ollama** (modelos de IA no seu PC, como serviço) |
| Ferramentas | **Mailpit** (caixa de e-mails de teste), **Git** + Git Bash, **Notepad++**, **WinSCP** (SFTP/FTP), **Cloudflare Tunnel** e atalho para o **FileZilla** |

Escolha a versão de cada um ou deixe em **Mais recente**. Dá para ter várias versões instaladas e trocar a ativa com um clique.

## Recursos

### 📊 Painel de Projetos
Uma visão geral de todos os projetos da pasta `www`, na aba **Painel de Projetos** e também em **`http://localhost/`** (ou `http://localhost/_jjphpmy/`).

- **Painel geral:** totais (projetos, commits em 7 e 30 dias, alterações não commitadas, parados), gráfico de commits por semana, busca, filtros por stack, git, atividade e família, e ordem por nome (A–Z, Z–A) ou pelo commit mais e menos recente. Pastas que não são projeto podem ser escondidas.
- **Repositórios em subpastas:** uma pasta com vários repositórios git dentro (por exemplo `meucliente/sistema/backend` e `frontend`) vira um projeto para cada repositório.
- **Painel de cada projeto:** README, linguagens e dependências; commits com diff; gráficos (commits por semana, linhas por mês, horários, autores, arquivos mais alterados); árvore de arquivos com visualizador. Valores de `.env` e chaves ficam escondidos até você pedir.
- **Projetos semelhantes:** encontra cópias e sistemas que compartilham o mesmo núcleo de código, agrupa em famílias e compara dois projetos lado a lado.
- **Abrir no VS Code** com um clique.
- **Abrir com IA:** abre o projeto no terminal com a CLI de IA escolhida (Claude Code, Codex, Copilot, Gemini, Kilo, OpenCode, Kimi, Kiro, Cursor CLI, Aider ou uma que você cadastrar), já continuando a última conversa daquela pasta, ou num editor com IA (Antigravity, Cursor, Windsurf). O login em cada IA é feito por você.
- **Só leitura e seguro:** o git nunca acessa a internet pelo painel, e a página web só responde neste computador (nunca pelo link do Compartilhar).

### 🤖 IA no seu projeto
As CLIs e o login são seus: o JJPHPMY instala pela aba Pacotes (se você quiser) e conduz o trabalho, mas cada IA usa a conta que você configurou nela. O JJPHPMY nunca guarda chaves.

- **Aba IA em cada projeto:** escolha a IA (Claude Code ou Codex) e o modo (**planejar / somente leitura**, **pode editar arquivos** ou **pode editar e rodar comandos**, este com confirmação), escreva a orientação e acompanhe a resposta ao vivo. No fim aparecem os arquivos alterados, com diff **lado a lado** ou na mesma coluna e **Desfazer** (tudo ou arquivo por arquivo), sem nunca fazer commit. Também tem histórico, modelos de orientação e "continuar a conversa".
- **Monitor de IA:** as execuções em andamento e recentes de todos os projetos, as alterações ainda não commitadas (mesmo de uma IA aberta no terminal) e os projetos que estão no mesmo branch de feature.
- **Orquestrador (features em vários projetos):** descreva uma feature, escolha os projetos (por exemplo `meucliente_api` e `meucliente_bff`) e a IA (**Claude Code** ou **Codex CLI**), e o JJPHPMY conduz uma IA por projeto pelas fases **Contratos → Specs → Planos → Build → Review → Sync**, com barra de fases, tempos e custo. Você aprova contratos, specs e planos; o Build trabalha em fatias pequenas; a Review aponta os problemas e o **Corrigir com IA** resolve. No fim, **commit e push** são propostos para cada projeto e só acontecem com o seu clique. Os documentos ficam em `specs/{feature}/` de cada projeto, e o JJPHPMY cria o branch `feature/{nome}` (só com a pasta limpa).
- **Modelos locais com o Ollama:** instale o **Ollama** pela aba Pacotes, inicie em Serviços e Portas e baixe um modelo em Configurações (por exemplo `qwen3-coder:30b`). A aba IA, as Features e o "Abrir com IA" ganham **Claude Code + Ollama** e **Codex + Ollama**, com cada modelo baixado na lista (por exemplo "Claude Code + Ollama: qwen3-coder:30b"): o mesmo agente, rodando com o modelo do seu PC, sem conta e sem custo por uso. Precisa de bastante memória de vídeo ou RAM.
- **Notificação do Windows** quando uma IA termina ou uma feature espera a sua aprovação (com a janela minimizada ou na bandeja).
- **Desfazer seguro:** o ponto de restauração fica numa pasta do JJPHPMY, fora do `.git` do projeto, então o `git gc` não o apaga. O botão **Limitações** (no Monitor de IA) lista o que ainda tem cuidado especial.

### 🚀 Novo projeto com um clique
Escolha um modelo, digite o nome e pronto: o projeto é criado em `www` e já abre em `http://nome.test`.

- Laravel + **Vue** (Inertia), Laravel + **React** (Inertia), Laravel + **Livewire**
- **Laravel** (API ou projeto simples) e **Symfony**
- **Vite** + Vue, React ou Svelte
- **WordPress** em português, já com o banco criado e o `wp-config.php` pronto
- **PHP puro**

### 🐘 PHP do seu jeito
- **PHP por site**, como o MultiPHP do cPanel: cada site pode usar uma versão diferente do PHP (Apache e Nginx).
- **Xdebug** com um clique: o JJPHPMY baixa a DLL oficial certa para cada PHP (porta 9003, extensão PHP Debug do VS Code).
- **Extensões do PHP** ligadas e desligadas em caixas de marcar.

### 🔗 Compartilhar site
- Botão **Compartilhar** em cada site: cria um link público temporário `https://...trycloudflare.com` (Cloudflare Tunnel, sem conta) para mostrar o site a um cliente. Clique em **Parar** e o link deixa de funcionar.

### 🖥️ Serviços sob controle
- **Iniciar, parar e reiniciar** cada serviço, ou todos de uma vez, pela janela ou pelo ícone da bandeja.
- **Avisa quem está usando a porta** (ex.: "a porta 80 está em uso por httpd.exe") antes de iniciar.
- Se um serviço parar sozinho, você é avisado com as últimas linhas do log.
- Ao fechar o JJPHPMY, **nada fica rodando escondido**.

### 🌐 Hosts virtuais e HTTPS automáticos
- Cada pasta em `www` vira um site `{nome}.test`, também com subdomínios (`api.loja.test`).
- Projetos Laravel abrem direto na pasta `public`.
- **HTTPS local** com uma autoridade certificadora própria, **restrita a `localhost` e `.test`**. Mesmo que alguém copie a chave, ela não serve para falsificar outros sites.

### ⚙️ Configuração pronta
- `httpd.conf`, `nginx.conf`, `php.ini`, `my.ini` e os demais arquivos são gerados com as portas e pastas escolhidas.
- **PHP já configurado:** principais extensões ativas, fuso de São Paulo e limites maiores de upload e memória. O `mail()` cai direto no **Mailpit**.
- **Suas edições são respeitadas:** arquivos alterados à mão não são sobrescritos.
- Os programas entram no **PATH do Windows**, e há um **Terminal** já configurado no menu.

### 📦 Migração fácil do Laragon e do XAMPP
- Detecta o **Laragon** (`C:\laragon`) e o **XAMPP** (`C:\xampp`), ou qualquer pasta que você escolher.
- Copia os sites (`www` / `htdocs`) **sem sobrescrever nada**.
- Importa os bancos do **MySQL** e do **MariaDB**. Com a mesma versão do MySQL, copia a pasta de dados inteira, mantendo usuários e senhas.
- **A instalação antiga só é lida, nunca alterada.**

### 💾 Backup automático
- Backup do MySQL, do MariaDB, do PostgreSQL e do MongoDB em `.zip`, no intervalo que você escolher (de hora em hora até semanal).
- Mantém os últimos N backups e apaga os mais antigos.
- Botões **Fazer backup agora** e **Restaurar**.

## Telas

### Pacotes
Escolha o que instalar: servidores web, linguagens, bancos de dados, cache e ferramentas. Cada pacote mostra a versão instalada e permite escolher a versão a baixar (ou deixar em **Mais recente**). As dependências são marcadas sozinhas, e a barra de progresso mostra o download, a verificação e a extração.

![Aba Pacotes](assets/screenshots/pacotes.png)

### Instalados
Todas as versões instaladas em `C:\jjphpmy\bin`, lado a lado. Marque qual versão fica **ativa** (a usada pelos serviços e pelo terminal), abra a pasta de cada uma ou remova as que não usa mais.

![Aba Instalados](assets/screenshots/instalados.png)

### Configurações
Iniciar com o Windows, idioma da interface (português, inglês, espanhol, francês, alemão, italiano, chinês, japonês e russo), pastas de sites e de dados, editor de configuração, PATH do Windows, hosts virtuais `{nome}.test`, backup automático e integração com IA.

![Aba Configurações](assets/screenshots/configuracoes.png)

### Serviços e Portas
Inicie, pare e reinicie cada serviço, ou todos de uma vez. Veja o status (rodando em verde, parado em vermelho), mude as portas, ligue o HTTPS e abra um **Terminal** já com PHP, Composer, Node.js e Git no PATH.

![Aba Serviços e Portas](assets/screenshots/servicos.png)

### Painel de Projetos
Todos os projetos de `www` em cards ou em lista, com totais, gráfico de commits, filtros e ordem. Clique num projeto para ver README, commits, gráficos, arquivos e projetos semelhantes. *(Print com projetos de exemplo.)*

![Aba Painel de Projetos](assets/screenshots/painel.png)

### Monitor de IA

As execuções de IA em andamento (com o que a IA está fazendo agora), as features do orquestrador, os projetos com alterações não commitadas e as execuções recentes, numa tela só. *(Print com dados de exemplo.)*

![Monitor de IA](assets/screenshots/monitor-ia.png)

### Features (orquestrador)

Uma feature em vários projetos: as fases (contratos, specs, planos, build, review e sync) com o tempo de cada uma, o custo, as fatias do build por projeto e as abas de alterações, eventos e documentos. *(Print com dados de exemplo.)*

![Features do orquestrador](assets/screenshots/features.png)

### Novo Projeto
Crie um projeto novo com um clique: Laravel + Vue, React ou Livewire, Laravel, Symfony, Vite + Vue, React ou Svelte, ou PHP puro. A saída do Composer e do npm aparece na tela, e o site `{nome}.test` fica pronto no final.

![Aba Novo Projeto](assets/screenshots/projetos.png)

### Importar
Traga os sites e os bancos de dados do **Laragon** ou do **XAMPP**. O JJPHPMY procura nos lugares padrão (`C:\laragon` e `C:\xampp`) ou na pasta que você escolher, sem alterar nada na instalação antiga. Também restaura backups do próprio JJPHPMY.

![Aba Importar](assets/screenshots/importar.png)

### Sobre
Versão, autor, licença, link do repositório e atualização automática (com o botão **Verificar atualização agora**). Em **Recursos e Funcionalidades**, um resumo do que o JJPHPMY faz, em cartões. Em **Contribua com o projeto**, escolha um valor de R$ 20 a R$ 100 para gerar o QR Code PIX ou o código "copia e cola".

![Aba Sobre](assets/screenshots/sobre-v0.4.0.png)

## Instalação

1. Baixe o **`jjphpmy_x.y.z_x64-setup.exe`** em [**Releases**](https://github.com/josejuniorgyn/jjphpmy/releases/latest).
2. Execute o instalador (não pede administrador).
3. Abra o JJPHPMY e, na aba **Pacotes**, marque o que quer usar (ex.: PHP, MySQL e phpMyAdmin).
4. Clique em **Instalar selecionados** e depois em **Iniciar tudo**.
5. Acesse **http://localhost** e **http://localhost/phpmyadmin**.

> **Aviso do Windows (SmartScreen):** o instalador ainda não tem assinatura de código paga. Se aparecer "O Windows protegeu o computador", clique em **Mais informações → Executar assim mesmo**.

### Requisitos
- Windows 10 ou 11, 64 bits.
- Microsoft Edge WebView2 (já vem no Windows 11; no Windows 10, o instalador cuida disso).

## Onde ficam os arquivos

```
C:\jjphpmy\
├── bin\      programas instalados (várias versões lado a lado)
├── etc\      arquivos de configuração (httpd.conf, php.ini, my.ini...)
├── data\     dados dos bancos
├── www\      seus sites → cada pasta vira {nome}.test
├── logs\     logs de cada serviço
└── backup\   backups automáticos
```

Tudo numa pasta só: fácil de achar, de fazer backup e de remover.

## Portas padrão

| Serviço | Porta |
|---|---|
| Apache | 80 (HTTPS 443) |
| Nginx | 8080 (HTTPS 8443) |
| MySQL ou MariaDB | 3306 |
| PostgreSQL | 5432 |
| MongoDB | 27017 |
| Redis | 6379 |
| Memcached | 11211 |
| Mailpit | 1025 (SMTP) e 8025 (painel web) |
| Ollama | 11434 |
| OpenSearch / Elasticsearch | 9200 / 9201 |

Todas podem ser alteradas na aba **Serviços e Portas**.

## Contribua com o projeto ☕

O JJPHPMY é gratuito. Se ele ajuda no seu dia a dia, apoie pelo **PIX**: na aba **Sobre** do programa há QR Codes.

Também é muito bem-vindo: ⭐ uma estrela no repositório, [sugestões e relatos de problemas](https://github.com/josejuniorgyn/jjphpmy/issues) e pull requests.

## Para desenvolvedores

Feito com **[Tauri 2](https://tauri.app)** (Rust + HTML/JS), por isso é tão leve.

## Licença

O JJPHPMY é **software livre**, distribuído sob a **[GNU GPL v3.0](LICENSE)** (ou posterior).

- ✅ Você pode usar, copiar, estudar, modificar e distribuir, inclusive para fins comerciais.
- 📝 Os créditos ao autor e o aviso de licença devem ser mantidos.
- 🔓 Quem distribuir uma versão modificada precisa disponibilizar o código-fonte sob a mesma licença GPL-3.0: derivados do JJPHPMY continuam sempre abertos.

Os programas que o JJPHPMY baixa (Apache, PHP, MySQL etc.) têm as licenças dos seus próprios projetos. As bibliotecas incluídas no Painel de Projetos (marked, DOMPurify, highlight.js e Chart.js) estão listadas em [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).

<div align="center">

Feito por **Jose Antonio de Melo Junior** · [josejuniorgyn@gmail.com](mailto:josejuniorgyn@gmail.com)

</div>
