<?php
/**
 * API do Painel de Projetos (página http://localhost/_jjphpmy/).
 * Gerado e atualizado pelo JJPHPMY; não edite (é regravado a cada versão).
 *
 * Regras (as mesmas do app, em Rust):
 * - só responde a pedidos do próprio PC, pelo endereço localhost, e nunca pelo
 *   link do "Compartilhar" (cabeçalhos Cf-* do Cloudflare);
 * - só lê; a única escrita é marcar/desmarcar "não é projeto" (POST, mesma origem);
 * - a interface manda só o nome da pasta e caminhos relativos, conferidos pelo resolver;
 * - git só leitura, sem rede, com argumentos separados (sem shell) e limite de 10 s;
 * - .git nunca é aberto; arquivos sensíveis vêm mascarados até "revelar".
 */

declare(strict_types=1);

const JJ_CONFIG = '{{config}}';
const MAX_TEXTO = 1048576;
const MAX_IMAGEM = 2097152;
const MAX_DIFF = 2000;
const MAX_BUSCA = 500;
const MAX_SAIDA = 8388608;
const LOG_FORMATO = '--pretty=format:%x1e%H%x1f%h%x1f%an%x1f%ae%x1f%at%x1f%s';
const OCULTOS = ['.git', 'vendor', 'node_modules', 'storage/framework', '.idea', 'dist', 'build'];
const SENSIVEIS = ['.env*', '*.pem', '*.key', '*.pfx', '*.p12', 'id_rsa*', 'auth.json', 'inc_mysqli.php', 'wp-config.php', '.htpasswd', 'credentials.json'];

final class Falha extends Exception
{
    public int $status;
    public function __construct(string $msg, int $status = 400)
    {
        parent::__construct($msg);
        $this->status = $status;
    }
}

/* ---------- Acesso só local ---------- */

/** Pedido do próprio PC, pelo localhost, sem passar pelo Cloudflare. */
function pedido_local(array $s): bool
{
    $ip = $s['REMOTE_ADDR'] ?? '';
    if (!in_array($ip, ['127.0.0.1', '::1'], true)) {
        return false;
    }
    $host = strtolower(trim((string)($s['HTTP_HOST'] ?? '')));
    $host = preg_replace('/:\d+$/', '', $host);
    if (!in_array($host, ['localhost', '127.0.0.1', '[::1]'], true)) {
        return false;
    }
    foreach ($s as $k => $_) {
        if (strncmp((string)$k, 'HTTP_CF_', 8) === 0) {
            return false;
        }
    }
    return true;
}

/** Escrita só de uma página do próprio localhost (contra outro site aberto no navegador). */
function mesma_origem(array $s): bool
{
    $site = $s['HTTP_SEC_FETCH_SITE'] ?? '';
    if ($site !== '' && $site !== 'same-origin') {
        return false;
    }
    $origem = $s['HTTP_ORIGIN'] ?? '';
    return (bool)preg_match('#^http://(localhost|127\.0\.0\.1|\[::1\])(:\d+)?$#i', $origem);
}

/* ---------- Configuração e caminhos ---------- */

function config(): array
{
    static $c = null;
    if ($c === null) {
        $c = json_decode((string)@file_get_contents(JJ_CONFIG), true);
        if (!is_array($c)) {
            throw new Falha('Configuração do painel não encontrada. Abra o JJPHPMY.', 500);
        }
    }
    return $c;
}

function pasta_ignorada(string $nome): bool
{
    return $nome === '' || $nome[0] === '.' || strncmp(strtolower($nome), '_jjphpmy', 8) === 0;
}

/** Nome de uma pasta de www ou, para repositórios git em subpastas, o caminho
 *  com "/" (meucliente/sistema/backend), até 4 partes, cada uma conferida. */
function pasta_valida(string $nome): void
{
    $partes = explode('/', $nome);
    $ruim = trim($nome) === '' || strlen($nome) > 400 || count($partes) > 4 || pasta_ignorada($partes[0]);
    foreach ($partes as $p) {
        $ruim = $ruim || trim($p) === '' || strlen($p) > 200 || preg_match('#[\\\\:\x00]#', $p) || strpos($p, '..') !== false || $p[0] === '.';
    }
    if ($ruim) {
        throw new Falha("Nome de projeto inválido: $nome");
    }
}

function dentro(string $base, string $alvo): bool
{
    $b = rtrim(strtolower($base), '\\/');
    $t = strtolower($alvo);
    return $t === $b || strncmp($t, $b . '\\', strlen($b) + 1) === 0 || strncmp($t, $b . '/', strlen($b) + 1) === 0;
}

/** Caminho absoluto de $rel dentro do projeto $pasta (que precisa existir). */
function resolver(string $www, string $pasta, string $rel = ''): string
{
    pasta_valida($pasta);
    $base = realpath($www . DIRECTORY_SEPARATOR . $pasta);
    if ($base === false || !is_dir($base)) {
        throw new Falha("Projeto não encontrado: $pasta", 404);
    }
    // O nome real (nome curto 8.3, maiúsculas) também passa pela regra.
    $topo = realpath($www . DIRECTORY_SEPARATOR . explode('/', $pasta)[0]);
    if (pasta_ignorada(basename($base)) || ($topo !== false && pasta_ignorada(basename($topo)))) {
        throw new Falha("Nome de projeto inválido: $pasta");
    }
    $rel = ltrim(str_replace('/', '\\', trim($rel)), '\\');
    if (strpbrk($rel, ":\0") !== false) {
        throw new Falha("Caminho inválido: $rel");
    }
    if ($rel === '') {
        return $base;
    }
    $alvo = realpath($base . '\\' . $rel);
    if ($alvo === false) {
        throw new Falha("Arquivo não encontrado: $rel", 404);
    }
    if (!dentro($base, $alvo)) {
        throw new Falha('Caminho fora do projeto.', 403);
    }
    return $alvo;
}

function sem_git(string $rel): void
{
    foreach (preg_split('#[/\\\\]#', $rel) as $parte) {
        if (strcasecmp(trim($parte), '.git') === 0) {
            throw new Falha('A pasta .git não é mostrada pelo painel.', 403);
        }
    }
}

/** Caminho relativo para o git (o arquivo pode já não existir). */
function rel_valido(string $rel): string
{
    $r = str_replace('\\', '/', trim($rel));
    $partes = explode('/', $r);
    if ($r === '' || strlen($r) > 1000 || $r[0] === '/' || $r[0] === '-' || strpbrk($r, ":\0") !== false || in_array('..', $partes, true) || in_array('', $partes, true)) {
        throw new Falha("Caminho inválido: $rel");
    }
    return $r;
}

function hash_valido(string $h): void
{
    if (!preg_match('/^[0-9a-f]{7,40}$/D', $h)) {
        throw new Falha("Commit inválido: $h");
    }
}

function branch_valida(string $b): void
{
    $ok = preg_match('/^[^\s~^:?*\[\\\\\x00-\x1f\x7f]{1,200}$/D', $b) && strpos($b, '..') === false && strpos($b, '@{') === false
        && strpos($b, '//') === false && !preg_match('#^[-/.]|[/.]$|\.lock$#', $b);
    if (!$ok) {
        throw new Falha("Branch inválida: $b");
    }
}

/* ---------- Git (só leitura) ---------- */

/** Roda o git com argumentos separados (proc_open sem shell). Devolve [código, saída]. */
function git_any(string $dir, array $args): array
{
    $git = config()['git'] ?? '';
    if ($git === '' || !is_file($git)) {
        throw new Falha('Git não instalado. Instale o Git na aba Pacotes do JJPHPMY.', 500);
    }
    $cmd = array_merge([$git, '-c', 'safe.directory=*', '-c', 'core.quotepath=off', '-c', 'color.ui=never', '-c', 'core.fsmonitor=false',
        '-c', 'protocol.ext.allow=never', '-c', 'gc.auto=0', '-c', 'maintenance.auto=false', '-c', 'diff.external='], $args);
    $env = getenv();
    $env['GIT_TERMINAL_PROMPT'] = '0';
    $env['GIT_OPTIONAL_LOCKS'] = '0';
    $env['LC_ALL'] = 'C';
    $proc = proc_open($cmd, [0 => ['pipe', 'r'], 1 => ['pipe', 'w'], 2 => ['pipe', 'w']], $pipes, $dir, $env, ['bypass_shell' => true]);
    if (!is_resource($proc)) {
        throw new Falha('Não foi possível rodar o git.', 500);
    }
    fclose($pipes[0]);
    stream_set_blocking($pipes[1], false);
    stream_set_blocking($pipes[2], false);
    $out = '';
    $fim = microtime(true) + 10;
    while (true) {
        $ler = [$pipes[1], $pipes[2]];
        $w = $e = null;
        if (@stream_select($ler, $w, $e, 0, 100000) !== false) {
            foreach ($ler as $p) {
                $bloco = fread($p, 65536);
                if ($p === $pipes[1] && $bloco !== false && strlen($out) < MAX_SAIDA) {
                    $out .= $bloco;
                }
            }
        }
        $st = proc_get_status($proc);
        if (!$st['running']) {
            $out .= (string)stream_get_contents($pipes[1]);
            break;
        }
        if (microtime(true) > $fim) {
            proc_terminate($proc);
            throw new Falha('O git demorou mais de 10 s.', 504);
        }
    }
    fclose($pipes[1]);
    fclose($pipes[2]);
    proc_close($proc);
    return [$st['exitcode'], substr($out, 0, MAX_SAIDA)];
}

function git(string $dir, array $args): string
{
    [$cod, $out] = git_any($dir, $args);
    if ($cod !== 0) {
        throw new Falha('git ' . ($args[0] ?? '') . " terminou com código $cod.", 500);
    }
    return $out;
}

function parse_log(string $texto): array
{
    $lista = [];
    foreach (explode("\x1e", $texto) as $bloco) {
        $bloco = ltrim($bloco, "\r\n");
        $pos = strpos($bloco, "\n");
        $cab = rtrim($pos === false ? $bloco : substr($bloco, 0, $pos), "\r");
        $resto = $pos === false ? '' : substr($bloco, $pos + 1);
        $f = explode("\x1f", $cab, 6);
        if (count($f) < 6 || strlen($f[0]) < 7) {
            continue;
        }
        $c = ['hash' => $f[0], 'curto' => $f[1], 'autor' => $f[2], 'email' => $f[3], 'data' => (int)$f[4], 'msg' => $f[5], 'arquivos' => 0, 'mais' => 0, 'menos' => 0];
        if (preg_match('/(\d+) files? changed(?:, (\d+) insertions?\(\+\))?(?:, (\d+) deletions?\(-\))?/', $resto, $m)) {
            $c['arquivos'] = (int)$m[1];
            $c['mais'] = (int)($m[2] ?? 0);
            $c['menos'] = (int)($m[3] ?? 0);
        }
        $lista[] = $c;
    }
    return $lista;
}

/* ---------- Arquivos ---------- */

function sensivel(string $nome): bool
{
    $n = strtolower($nome);
    foreach (SENSIVEIS as $p) {
        $p = strtolower($p);
        if ($p[0] === '*' ? str_ends_with($n, substr($p, 1)) : (str_ends_with($p, '*') ? str_starts_with($n, substr($p, 0, -1)) : $n === $p)) {
            return true;
        }
    }
    return false;
}

/** Troca os valores depois de = ou : por ••••; em PHP, também o texto entre aspas. */
function mascarar(string $nome, string $texto): string
{
    $saida = [];
    $chave = false;
    $php = str_ends_with(strtolower($nome), '.php');
    foreach (preg_split('/\r?\n/', $texto) as $linha) {
        if (str_starts_with($linha, '-----BEGIN')) {
            $chave = true;
            $saida[] = $linha;
            continue;
        }
        if (str_starts_with($linha, '-----END')) {
            $chave = false;
            $saida[] = $linha;
            continue;
        }
        if ($chave) {
            $saida[] = '••••';
            continue;
        }
        $l = preg_replace('/^(\s*[^\s#;\/][^=:]*?\s*[=:]\s*)(\S.*)$/u', '$1••••', $linha) ?? $linha;
        $t = ltrim($l);
        if ($php && !str_starts_with($t, '//') && !str_starts_with($t, '#') && !str_starts_with($t, '*') && !str_starts_with($t, '/*')) {
            $l = preg_replace('/\'(?:[^\'\\\\]|\\\\.)*\'|"(?:[^"\\\\]|\\\\.)*"/u', "'••••'", $l) ?? $l;
        }
        $saida[] = $l;
    }
    return implode("\n", $saida);
}

const CP1252 = ['€', "\u{81}", '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', "\u{8d}", 'Ž', "\u{8f}",
    "\u{90}", '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', "\u{9d}", 'ž', 'Ÿ'];

function texto_utf8(string $bytes, bool $cortado): string
{
    if (mb_check_encoding($bytes, 'UTF-8')) {
        return $bytes;
    }
    if ($cortado) {
        // Cortado no limite pode terminar no meio de um caractere.
        for ($i = 1; $i <= 3; $i++) {
            $parte = substr($bytes, 0, -$i);
            if (mb_check_encoding($parte, 'UTF-8')) {
                return $parte;
            }
        }
    }
    $s = '';
    $n = strlen($bytes);
    for ($i = 0; $i < $n; $i++) {
        $b = ord($bytes[$i]);
        $s .= $b < 0x80 ? $bytes[$i] : ($b < 0xa0 ? CP1252[$b - 0x80] : mb_chr($b, 'UTF-8'));
    }
    return $s;
}

function linguagem(string $nome): string
{
    $n = strtolower($nome);
    if (str_starts_with($n, '.env') || $n === '.htaccess' || str_ends_with($n, '.conf')) {
        return 'ini';
    }
    $ext = pathinfo($n, PATHINFO_EXTENSION);
    $mapa = ['php' => 'php', 'phtml' => 'php', 'js' => 'javascript', 'mjs' => 'javascript', 'cjs' => 'javascript', 'jsx' => 'javascript',
        'ts' => 'typescript', 'tsx' => 'typescript', 'vue' => 'xml', 'html' => 'xml', 'htm' => 'xml', 'xml' => 'xml', 'svg' => 'xml',
        'css' => 'css', 'scss' => 'scss', 'sass' => 'scss', 'sql' => 'sql', 'json' => 'json', 'md' => 'markdown', 'ini' => 'ini',
        'env' => 'ini', 'cfg' => 'ini', 'py' => 'python', 'sh' => 'bash', 'bat' => 'dos', 'cmd' => 'dos', 'yml' => 'yaml', 'yaml' => 'yaml',
        'diff' => 'diff', 'patch' => 'diff'];
    return $mapa[$ext] ?? 'plaintext';
}

const IMAGENS = ['png' => 'image/png', 'jpg' => 'image/jpeg', 'jpeg' => 'image/jpeg', 'gif' => 'image/gif', 'webp' => 'image/webp',
    'svg' => 'image/svg+xml', 'ico' => 'image/x-icon', 'bmp' => 'image/bmp'];

function arquivo(string $www, string $pasta, string $caminho, bool $revelar): array
{
    sem_git($caminho);
    $path = resolver($www, $pasta, $caminho);
    if (!is_file($path)) {
        throw new Falha("Não é um arquivo: $caminho");
    }
    $nome = basename($path);
    $tamanho = (int)filesize($path);
    $a = ['tipo' => 'texto', 'conteudo' => null, 'mascarado' => false, 'truncado' => false, 'tamanho' => $tamanho, 'linguagem' => linguagem($nome)];
    $mime = IMAGENS[strtolower(pathinfo($nome, PATHINFO_EXTENSION))] ?? null;
    if ($mime !== null) {
        $a['tipo'] = 'imagem';
        if ($tamanho <= MAX_IMAGEM) {
            $a['conteudo'] = "data:$mime;base64," . base64_encode((string)file_get_contents($path));
        }
        return $a;
    }
    $bytes = (string)file_get_contents($path, false, null, 0, MAX_TEXTO);
    if (strpos(substr($bytes, 0, 8000), "\0") !== false) {
        $a['tipo'] = 'binario';
        return $a;
    }
    $a['truncado'] = $tamanho > MAX_TEXTO;
    $texto = texto_utf8($bytes, $a['truncado']);
    if (sensivel($nome) && !$revelar) {
        $a['mascarado'] = true;
        $texto = mascarar($nome, $texto);
    }
    $a['conteudo'] = $texto;
    return $a;
}

function arvore(string $www, string $pasta, string $dir): array
{
    sem_git($dir);
    $base = resolver($www, $pasta);
    $alvo = resolver($www, $pasta, $dir);
    if (!is_dir($alvo)) {
        throw new Falha("Não é uma pasta: $dir");
    }
    $rel = trim(str_replace('\\', '/', trim($dir)), '/');
    $lista = [];
    foreach (scandir($alvo) ?: [] as $nome) {
        if ($nome === '.' || $nome === '..' || strcasecmp($nome, '.git') === 0) {
            continue;
        }
        $p = $alvo . '\\' . $nome;
        $caminho = strtolower($rel === '' ? $nome : "$rel/$nome");
        $oculto = false;
        foreach (OCULTOS as $o) {
            if ($caminho === $o || str_ends_with($caminho, "/$o")) {
                $oculto = true;
            }
        }
        $pastaSim = is_dir($p);
        $lista[] = ['nome' => $nome, 'tipo' => $pastaSim ? 'pasta' : 'arquivo', 'tamanho' => $pastaSim ? 0 : (int)@filesize($p),
            'mtime' => (int)@filemtime($p), 'oculto' => $oculto, 'ignorado' => false];
    }
    usort($lista, fn($a, $b) => [$a['tipo'] !== 'pasta', strtolower($a['nome'])] <=> [$b['tipo'] !== 'pasta', strtolower($b['nome'])]);
    $lista = array_slice($lista, 0, 5000);
    if (is_dir($base . '\\.git') && $lista) {
        foreach (array_chunk($lista, 200, true) as $bloco) {
            $args = ['check-ignore', '--'];
            foreach ($bloco as $e) {
                $args[] = $rel === '' ? $e['nome'] : $rel . '/' . $e['nome'];
            }
            try {
                [, $out] = git_any($base, $args);
            } catch (Falha $e) {
                break;
            }
            foreach (preg_split('/\r?\n/', trim($out)) as $linha) {
                $n = basename(rtrim(trim($linha), '/'));
                foreach ($lista as $i => $e) {
                    if ($e['nome'] === $n) {
                        $lista[$i]['ignorado'] = true;
                    }
                }
            }
        }
    }
    return $lista;
}

function buscar(string $www, string $pasta, string $termo): array
{
    $base = resolver($www, $pasta);
    $termo = mb_strtolower(trim($termo));
    if (mb_strlen($termo) < 2) {
        throw new Falha('Digite pelo menos 2 letras.');
    }
    $saida = [];
    $pilha = [[$base, '']];
    while ($pilha) {
        [$dir, $rel] = array_pop($pilha);
        $nomes = scandir($dir) ?: [];
        sort($nomes);
        foreach ($nomes as $nome) {
            if ($nome === '.' || $nome === '..') {
                continue;
            }
            $p = "$dir\\$nome";
            if (is_link($p)) {
                continue;
            }
            $caminho = $rel === '' ? $nome : "$rel/$nome";
            if (is_dir($p)) {
                $low = strtolower($caminho);
                $pular = strcasecmp($nome, '.git') === 0;
                foreach (OCULTOS as $o) {
                    $pular = $pular || $low === $o || str_ends_with($low, "/$o");
                }
                if (!$pular) {
                    $pilha[] = [$p, $caminho];
                }
            } elseif (str_contains(mb_strtolower($nome), $termo)) {
                $saida[] = $caminho;
                if (count($saida) >= MAX_BUSCA) {
                    return $saida;
                }
            }
        }
    }
    usort($saida, fn($a, $b) => strcasecmp($a, $b));
    return $saida;
}

/* ---------- Cache (gravado pelo app) ---------- */

function cache_json(string $nome): ?array
{
    $d = json_decode((string)@file_get_contents(config()['cache'] . '/' . $nome), true);
    return is_array($d) ? $d : null;
}

function painel(): array
{
    $c = config();
    $p = cache_json('projetos.json');
    if ($p !== null && strcasecmp($p['www'] ?? '', $c['www']) === 0) {
        return $p;
    }
    return varredura_minima($c['www']);
}

/** Sem o cache do app: só as pastas, com a branch e o último commit. */
function varredura_minima(string $www): array
{
    $nao = json_decode((string)@file_get_contents(config()['etc'] . '/nao-projetos.json'), true) ?: [];
    $sites = config()['sites'] ?? [];
    $projetos = [];
    foreach (scandir($www) ?: [] as $nome) {
        if ($nome === '.' || $nome === '..' || pasta_ignorada($nome) || !is_dir("$www/$nome")) {
            continue;
        }
        $naoProjeto = in_array(strtolower($nome), array_map('strtolower', $nao), true);
        $p = ['pasta' => $nome, 'host' => $sites[$nome]['host'] ?? '', 'url' => $sites[$nome]['url'] ?? '', 'httpsUrl' => $sites[$nome]['httpsUrl'] ?? null,
            'caminho' => "$www/$nome", 'stack' => [], 'stackDetalhe' => [], 'banco' => null, 'tamanhoBytes' => 0, 'arquivos' => 0, 'linguagens' => [],
            'git' => ['tem' => is_dir("$www/$nome/.git"), 'alteracoes' => ['m' => 0, 'a' => 0, 'd' => 0, 'u' => 0], 'semanas12' => [], 'commits7d' => 0, 'commits30d' => 0],
            'modificadoEm' => (int)@filemtime("$www/$nome"), 'parado90d' => false, 'temReadme' => false, 'temClaudeMd' => is_file("$www/$nome/CLAUDE.md"),
            'temDocs' => is_dir("$www/$nome/docs"), 'familia' => null, 'semelhantes' => [], 'truncado' => false, 'naoProjeto' => $naoProjeto];
        if (!$naoProjeto && $p['git']['tem']) {
            try {
                $c = parse_log(git("$www/$nome", ['log', '-1', LOG_FORMATO, 'HEAD', '--']))[0] ?? null;
                if ($c) {
                    $p['git']['ultimoCommit'] = ['hash' => $c['curto'], 'msg' => $c['msg'], 'autor' => $c['autor'], 'data' => $c['data']];
                }
                $p['git']['branch'] = trim(git("$www/$nome", ['rev-parse', '--abbrev-ref', 'HEAD']));
            } catch (Falha $e) {
            }
        }
        $projetos[] = $p;
    }
    return ['geradoEm' => time(), 'www' => $www, 'projetos' => $projetos, 'familias' => [], 'aviso' => 'Abra o JJPHPMY para calcular estatísticas e semelhanças.',
        'resumo' => ['total' => count($projetos), 'comGit' => count(array_filter($projetos, fn($x) => $x['git']['tem'])), 'commits7d' => 0, 'commits30d' => 0,
            'sujos' => 0, 'parados90d' => 0, 'familias' => 0, 'semanas' => []]];
}

function detalhe(string $www, string $pasta): array
{
    $dir = resolver($www, $pasta);
    $projeto = null;
    foreach (painel()['projetos'] as $p) {
        if ($p['pasta'] === $pasta) {
            $projeto = $p;
        }
    }
    if ($projeto === null) {
        throw new Falha("Projeto não encontrado: $pasta", 404);
    }
    $d = ['projeto' => $projeto, 'readme' => null, 'readmeNome' => null, 'deps' => [], 'scripts' => [], 'branches' => [], 'instrucoes' => []];
    foreach (['readme.md', 'readme', 'readme.txt'] as $quer) {
        foreach (scandir($dir) ?: [] as $nome) {
            if (strtolower($nome) === $quer && is_file("$dir\\$nome") && $d['readme'] === null) {
                $d['readme'] = texto_utf8((string)file_get_contents("$dir\\$nome", false, null, 0, 524288), true);
                $d['readmeNome'] = $nome;
            }
        }
    }
    $mapa = function ($v): array {
        $o = [];
        foreach (is_array($v) ? $v : [] as $k => $x) {
            $o[(string)$k] = is_array($x) ? implode(' && ', array_filter($x, 'is_string')) : (string)$x;
        }
        return $o;
    };
    $composer = json_decode((string)@file_get_contents("$dir\\composer.json"), true);
    if (is_array($composer)) {
        $d['deps']['composer'] = $mapa($composer['require'] ?? []);
        $d['scripts']['composer'] = $mapa($composer['scripts'] ?? []);
    }
    $pkg = json_decode((string)@file_get_contents("$dir\\package.json"), true);
    if (is_array($pkg)) {
        $d['deps']['npm'] = $mapa($pkg['dependencies'] ?? []);
        $d['scripts']['npm'] = $mapa($pkg['scripts'] ?? []);
    }
    if (!empty($projeto['git']['tem'])) {
        try {
            $d['branches'] = array_values(array_filter(preg_split('/\r?\n/', git($dir, ['for-each-ref', '--format=%(refname:short)', 'refs/heads'])), 'strlen'));
        } catch (Falha $e) {
        }
    }
    foreach (['CLAUDE.md', 'AGENTS.md', 'GEMINI.md'] as $f) {
        if (is_file("$dir\\$f")) {
            $d['instrucoes'][] = $f;
        }
    }
    return $d;
}

function commits(string $dir, array $q): array
{
    $limite = max(1, min(200, (int)($q['limite'] ?? 50)));
    $args = ['log', '--no-merges', '--no-ext-diff', '--no-textconv', '--date=unix', LOG_FORMATO, '--shortstat', '-n' . ($limite + 1), '--skip=' . max(0, (int)($q['skip'] ?? 0))];
    $busca = trim((string)($q['busca'] ?? ''));
    $autor = trim((string)($q['autor'] ?? ''));
    if ($busca !== '' || $autor !== '') {
        array_push($args, '-i', '--fixed-strings');
    }
    if ($busca !== '') {
        $args[] = "--grep=$busca";
    }
    if ($autor !== '') {
        $args[] = "--author=$autor";
    }
    $branch = (string)($q['branch'] ?? '');
    if ($branch !== '') {
        branch_valida($branch);
        $args[] = "refs/heads/$branch";
    } else {
        $args[] = 'HEAD';
    }
    $args[] = '--';
    $lista = parse_log(git($dir, $args));
    return ['commits' => array_slice($lista, 0, $limite), 'temMais' => count($lista) > $limite];
}

function commit_diff(string $dir, string $hash, string $caminho, bool $revelar): array
{
    hash_valido($hash);
    $rel = rel_valido($caminho);
    $out = git($dir, ['show', '--no-color', '--no-ext-diff', '--no-textconv', '--no-renames', '--format=', $hash, '--', $rel]);
    $linhas = preg_split('/\r?\n/', $out);
    $truncado = count($linhas) > MAX_DIFF;
    $linhas = array_slice($linhas, 0, MAX_DIFF);
    $nome = basename($rel);
    $mascarado = sensivel($nome) && !$revelar;
    if ($mascarado) {
        foreach ($linhas as $i => $l) {
            $c = $l[0] ?? '';
            if (in_array($c, ['+', '-', ' '], true) && !str_starts_with($l, '+++') && !str_starts_with($l, '---')) {
                $linhas[$i] = $c . mascarar($nome, substr($l, 1));
            }
        }
    }
    return ['texto' => implode("\n", $linhas), 'truncado' => $truncado, 'mascarado' => $mascarado];
}

function stats(string $dir): array
{
    $out = git($dir, ['log', '--since=1.year', '--no-merges', '--no-renames', '--no-ext-diff', '--no-textconv', '--date=format-local:%Y-%m|%a|%H',
        '--pretty=format:%x1e%at%x1f%an%x1f%ad', '--numstat', 'HEAD', '--']);
    $semana = 604800;
    $agora = time();
    $dias = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
    $st = ['semanas52' => array_fill(0, 52, 0), 'meses' => [], 'calor' => array_fill(0, 7, array_fill(0, 24, 0)), 'autores' => [], 'arquivos' => [], 'commits' => 0];
    $meses = $autores = $arquivos = [];
    foreach (explode("\x1e", $out) as $bloco) {
        $bloco = ltrim($bloco, "\r\n");
        $pos = strpos($bloco, "\n");
        $f = explode("\x1f", rtrim($pos === false ? $bloco : substr($bloco, 0, $pos), "\r"), 3);
        if (!ctype_digit(trim($f[0] ?? ''))) {
            continue;
        }
        $st['commits']++;
        $idade = $agora - (int)$f[0];
        if ($idade >= 0 && $idade < 52 * $semana) {
            $st['semanas52'][51 - intdiv($idade, $semana)]++;
        }
        $autor = trim($f[1] ?? '') ?: '(sem nome)';
        $autores[$autor] = ($autores[$autor] ?? 0) + 1;
        $local = explode('|', $f[2] ?? '');
        $mes = trim($local[0] ?? '');
        $dia = array_search(trim($local[1] ?? ''), $dias, true);
        $hora = (int)($local[2] ?? -1);
        if ($dia !== false && $hora >= 0 && $hora < 24) {
            $st['calor'][$dia][$hora]++;
        }
        $meses[$mes] ??= [0, 0];
        foreach (preg_split('/\r?\n/', $pos === false ? '' : substr($bloco, $pos + 1)) as $l) {
            $p = explode("\t", $l, 3);
            if (count($p) < 3) {
                continue;
            }
            $meses[$mes][0] += (int)$p[0];
            $meses[$mes][1] += (int)$p[1];
            $arq = trim($p[2]);
            $arquivos[$arq] = ($arquivos[$arq] ?? 0) + 1;
        }
    }
    ksort($meses);
    foreach ($meses as $m => [$mais, $menos]) {
        if ($m !== '') {
            $st['meses'][] = ['mes' => $m, 'mais' => $mais, 'menos' => $menos];
        }
    }
    $top = function (array $mapa, int $n): array {
        uksort($mapa, fn($a, $b) => [$mapa[$b], $a] <=> [$mapa[$a], $b]);
        $o = [];
        foreach (array_slice($mapa, 0, $n, true) as $nome => $total) {
            $o[] = ['nome' => (string)$nome, 'total' => $total];
        }
        return $o;
    };
    $st['autores'] = $top($autores, 10);
    $st['arquivos'] = $top($arquivos, 15);
    return $st;
}

function comparar(string $www, string $a, string $b): array
{
    resolver($www, $a);
    resolver($www, $b);
    $h = cache_json('hashes.json') ?? [];
    if (!isset($h[$a], $h[$b])) {
        throw new Falha('Sem impressão digital desses projetos: abra o JJPHPMY e clique em Atualizar.', 404);
    }
    $fa = $h[$a]['arquivos'] ?? [];
    $fb = $h[$b]['arquivos'] ?? [];
    $c = ['identicos' => [], 'diferentes' => [], 'soA' => [], 'soB' => [], 'cortado' => false];
    foreach ($fa as $p => [$sa, , $ha]) {
        if (!isset($fb[$p])) {
            $c['soA'][] = $p;
            continue;
        }
        [$sb, , $hb] = $fb[$p];
        $igual = ($ha === '' || $hb === '') ? ($sa === $sb && $ha === $hb) : $ha === $hb;
        $c[$igual ? 'identicos' : 'diferentes'][] = (string)$p;
    }
    foreach ($fb as $p => $_) {
        if (!isset($fa[$p])) {
            $c['soB'][] = (string)$p;
        }
    }
    foreach (['identicos', 'diferentes', 'soA', 'soB'] as $k) {
        if (count($c[$k]) > 2000) {
            $c[$k] = array_slice($c[$k], 0, 2000);
            $c['cortado'] = true;
        }
    }
    return $c;
}

/** Única escrita: marca/desmarca "não é projeto" (o mesmo arquivo que o app usa). */
function marcar(string $www, string $pasta, bool $projeto): array
{
    resolver($www, $pasta);
    $arq = config()['etc'] . '/nao-projetos.json';
    $lista = json_decode((string)@file_get_contents($arq), true) ?: [];
    $lista = array_values(array_filter($lista, fn($x) => is_string($x) && strcasecmp($x, $pasta) !== 0));
    if (!$projeto) {
        $lista[] = $pasta;
    }
    usort($lista, 'strcasecmp');
    @mkdir(dirname($arq), 0777, true);
    $tmp = $arq . '.tmp';
    if (file_put_contents($tmp, json_encode($lista, JSON_PRETTY_PRINT | JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES)) === false || !rename($tmp, $arq)) {
        throw new Falha('Não foi possível gravar a lista de pastas.', 500);
    }
    return ['ok' => true, 'naoProjetos' => $lista];
}

/* ---------- Atendimento ---------- */

function responder(array $s, array $q, string $corpo): array
{
    if (!pedido_local($s)) {
        throw new Falha('Acesso permitido só neste computador, pelo endereço localhost.', 403);
    }
    $c = config();
    $www = $c['www'];
    $acao = (string)($q['acao'] ?? '');
    $pasta = (string)($q['pasta'] ?? '');
    $git = fn() => resolver($www, $pasta);
    if (($s['REQUEST_METHOD'] ?? 'GET') === 'POST') {
        if ($acao !== 'marcar' || !mesma_origem($s)) {
            throw new Falha('Pedido recusado.', 403);
        }
        $j = json_decode($corpo, true);
        return marcar($www, (string)($j['pasta'] ?? ''), (bool)($j['projeto'] ?? true));
    }
    return match ($acao) {
        'config' => ['idioma' => $c['idioma'] ?? 'pt-BR', 'www' => $www, 'sitePhp' => $c['sitePhp'] ?? (object)[], 'ferramentas' => $c['ferramentas'] ?? (object)[]],
        'overview' => painel(),
        'projeto' => detalhe($www, $pasta),
        'commits' => commits($git(), $q),
        'commit' => (function () use ($git, $q) {
            hash_valido((string)($q['hash'] ?? ''));
            $lista = [];
            foreach (preg_split('/\r?\n/', git($git(), ['show', '--no-ext-diff', '--name-status', '--no-renames', '--format=', (string)$q['hash'], '--'])) as $l) {
                $p = explode("\t", $l);
                if (count($p) >= 2 && $p[0] !== '') {
                    $lista[] = count($p) > 2 ? ['status' => $p[0][0], 'caminho' => $p[2], 'antigo' => $p[1]] : ['status' => $p[0][0], 'caminho' => $p[1]];
                }
            }
            return $lista;
        })(),
        'diff' => commit_diff($git(), (string)($q['hash'] ?? ''), (string)($q['caminho'] ?? ''), ($q['revelar'] ?? '0') === '1'),
        'stats' => stats($git()),
        'arvore' => arvore($www, $pasta, (string)($q['dir'] ?? '')),
        'arquivo' => arquivo($www, $pasta, (string)($q['caminho'] ?? ''), ($q['revelar'] ?? '0') === '1'),
        'buscar' => buscar($www, $pasta, (string)($q['termo'] ?? '')),
        'comparar' => comparar($www, (string)($q['a'] ?? ''), (string)($q['b'] ?? '')),
        default => throw new Falha("Ação desconhecida: $acao", 404),
    };
}

if (!defined('JJ_TESTE')) {
    @set_time_limit(20);
    header('Content-Type: application/json; charset=utf-8');
    header('X-Content-Type-Options: nosniff');
    header('Cache-Control: no-store');
    header('Referrer-Policy: no-referrer');
    try {
        echo json_encode(responder($_SERVER, $_GET, (string)file_get_contents('php://input')), JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES | JSON_INVALID_UTF8_SUBSTITUTE);
    } catch (Falha $e) {
        http_response_code($e->status);
        echo json_encode(['erro' => $e->getMessage()], JSON_UNESCAPED_UNICODE);
    } catch (Throwable $e) {
        http_response_code(500);
        echo json_encode(['erro' => 'Erro no painel: ' . $e->getMessage()], JSON_UNESCAPED_UNICODE);
    }
}
