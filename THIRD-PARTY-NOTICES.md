# Componentes de terceiros

O JJPHPMY é distribuído sob a licença GPL-3.0-or-later (veja `LICENSE`). Ele inclui as bibliotecas abaixo, usadas pelo **Painel de Projetos** (aba do app e página em `http://localhost/_jjphpmy/`). Todas têm licenças compatíveis com a GPL-3.0. Os textos completos das licenças estão em `src/vendor/licencas/`.

| Biblioteca | Versão | Uso | Licença | Arquivo |
|---|---|---|---|---|
| [marked](https://github.com/markedjs/marked) | 18.2.0 | Mostrar o README (Markdown) | MIT | `src/vendor/marked.umd.js` |
| [DOMPurify](https://github.com/cure53/DOMPurify) | 3.4.17 | Limpar o HTML do README antes de mostrar | Apache-2.0 ou MPL-2.0 (usada sob a Apache-2.0) | `src/vendor/purify.min.js` |
| [highlight.js](https://github.com/highlightjs/highlight.js) | 11.12.0 | Cores do código e dos diffs | BSD-3-Clause | `src/vendor/highlight.min.js`, `highlight-dos.min.js`, `highlight-github*.min.css` |
| [Chart.js](https://github.com/chartjs/Chart.js) | 4.6.1 | Gráficos | MIT | `src/vendor/chart.umd.min.js` |

As bibliotecas foram baixadas do registro oficial do npm, com a integridade (sha512) conferida, e não foram modificadas (só a linha `sourceMappingURL` foi retirada).

Os programas que o JJPHPMY instala (Apache, PHP, MySQL, Node.js e os demais) não fazem parte do instalador: são baixados das fontes oficiais quando o usuário pede, cada um com a sua própria licença.
