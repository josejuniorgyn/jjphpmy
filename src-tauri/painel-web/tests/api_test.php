<?php
/**
 * Testes do api.php com o PHP do JJPHPMY:
 *   C:\jjphpmy\bin\php\{versão}\php.exe src-tauri\painel-web\tests\api_test.php
 */
declare(strict_types=1);

define('JJ_TESTE', true);
require __DIR__ . '/../api.php';

$falhas = 0;
function ok(bool $cond, string $nome): void
{
    global $falhas;
    echo ($cond ? 'OK     ' : 'FALHOU ') . $nome . PHP_EOL;
    if (!$cond) {
        $falhas++;
    }
}

function recusa(callable $f): bool
{
    try {
        $f();
        return false;
    } catch (Falha $e) {
        return true;
    }
}

// Acesso só local, pelo localhost e sem Cloudflare.
$local = ['REMOTE_ADDR' => '127.0.0.1', 'HTTP_HOST' => 'localhost'];
ok(pedido_local($local), 'localhost aceito');
ok(pedido_local(['REMOTE_ADDR' => '::1', 'HTTP_HOST' => '127.0.0.1:8080']), '127.0.0.1 com porta aceito');
ok(!pedido_local(['REMOTE_ADDR' => '192.168.0.10', 'HTTP_HOST' => 'localhost']), 'outro IP recusado');
ok(!pedido_local(['REMOTE_ADDR' => '127.0.0.1', 'HTTP_HOST' => 'evil.com']), 'Host externo recusado (DNS rebinding)');
ok(!pedido_local(['REMOTE_ADDR' => '127.0.0.1', 'HTTP_HOST' => 'meucliente_site.test']), 'Host de site .test recusado');
ok(!pedido_local($local + ['HTTP_CF_RAY' => '8f00-GRU']), 'pedido pelo Cloudflare recusado');
ok(mesma_origem(['HTTP_ORIGIN' => 'http://localhost', 'HTTP_SEC_FETCH_SITE' => 'same-origin']), 'escrita da mesma origem aceita');
ok(!mesma_origem(['HTTP_ORIGIN' => 'https://evil.com', 'HTTP_SEC_FETCH_SITE' => 'cross-site']), 'escrita de outro site recusada');
ok(!mesma_origem([]), 'escrita sem Origin recusada');

// resolver: caminhos fora do projeto.
$www = sys_get_temp_dir() . '\\jjphpmy-api-teste';
@mkdir("$www\\Loja Nova ção\\src", 0777, true);
@mkdir("$www\\outro", 0777, true);
@mkdir("$www\\_jjphpmy", 0777, true);
file_put_contents("$www\\Loja Nova ção\\src\\a.php", '<?php echo 1;');
file_put_contents("$www\\outro\\segredo.txt", 'x');
ok(str_ends_with(resolver($www, 'Loja Nova ção', 'src/a.php'), 'a.php'), 'arquivo dentro do projeto');
foreach (['..\\..\\Windows\\win.ini', '../outro/segredo.txt', 'C:\\Windows', 'src/a.php:fluxo', '%2e%2e/outro/segredo.txt'] as $mau) {
    ok(recusa(fn() => resolver($www, 'Loja Nova ção', $mau)), "recusa $mau");
}
@mkdir("$www\\meucliente\\sistema\\backend", 0777, true);
ok(str_ends_with(resolver($www, 'meucliente/sistema/backend'), 'backend'), 'projeto em subpasta');
foreach (['..', 'a//b', 'meucliente/../outro', '_jjphpmy', '_jjphpmy/x', '.git', 'meucliente/.git', 'a/b/c/d/e', 'nao-existe', ''] as $mau) {
    ok(recusa(fn() => resolver($www, $mau)), "recusa pasta \"$mau\"");
}
$link = "$www\\Loja Nova ção\\atalho";
exec('cmd /c mklink /J "' . $link . '" "' . "$www\\outro" . '"');
ok(recusa(fn() => resolver($www, 'Loja Nova ção', 'atalho/segredo.txt')), 'junção para fora recusada');
@rmdir($link);
ok(recusa(fn() => sem_git('.git/config')) && recusa(fn() => sem_git('.GIT\\config')), '.git bloqueado');
ok(recusa(fn() => rel_valido('../x')) && recusa(fn() => rel_valido('-p')) && rel_valido('src\\a b.php') === 'src/a b.php', 'caminho relativo do git');
ok(recusa(fn() => hash_valido('--all')) && !recusa(fn() => hash_valido('a1b2c3d')), 'hash validado');
ok(recusa(fn() => branch_valida('--output=x')) && !recusa(fn() => branch_valida('feature/x@1')), 'branch validada');

// Máscara dos sensíveis.
$env = "# comentário\nDB_PASSWORD=s3gr3d0\nVAZIO=\n";
$m = mascarar('.env', $env);
ok(!str_contains($m, 's3gr3d0') && str_contains($m, 'DB_PASSWORD=••••') && str_contains($m, '# comentário'), '.env mascarado');
$php = mascarar('inc_mysqli.php', "<?php\n// conexão\ndefine('DB_PASS', 's3nha');\n\$c = mysqli_connect(\"localhost\", \"root\", \"0utra\");\n");
ok(!str_contains($php, 's3nha') && !str_contains($php, '0utra') && str_contains($php, '// conexão'), 'PHP sensível mascarado');
ok(sensivel('.env.production') && sensivel('SERVER.KEY') && !sensivel('index.php'), 'lista de sensíveis');
ok(texto_utf8("c\xe7\xe3o", false) === 'cção' && texto_utf8("\x93o\x94", false) === '“o”', 'Windows-1252');

// Parser do log (mesma fixture do Rust).
$log = parse_log((string)file_get_contents(__DIR__ . '/../../tests/fixtures/painel/git-log.txt'));
ok(count($log) === 4 && $log[0]['msg'] === 'Corrige cálculo | arredondamento (ação)' && $log[0]['mais'] === 10, 'parse_log');

exec('rmdir /s /q "' . $www . '"');
echo PHP_EOL . ($falhas ? "$falhas falha(s)" : 'Tudo certo') . PHP_EOL;
exit($falhas ? 1 : 0);
