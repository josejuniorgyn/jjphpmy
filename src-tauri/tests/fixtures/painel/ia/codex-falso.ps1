# CLI falsa do teste do orquestrador com o Codex: lê a orientação do stdin e
# responde no formato do "codex exec --json". Não acessa a rede.
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$entrada = [Console]::In.ReadToEnd()
function Sai($obj) { [Console]::Out.WriteLine(($obj | ConvertTo-Json -Compress -Depth 8)) }
function Texto($t) { Sai @{ type = "item.completed"; item = @{ id = "item_1"; type = "agent_message"; text = $t } } }

Sai @{ type = "thread.started"; thread_id = "01a22379-5d32-76e3-adfd-79b2482169a8" }
Sai @{ type = "turn.started" }
if ($entrada -match '<!-- arquivo: (\S+) -->') {
  $nome = $Matches[1]
  $doc = switch ($nome) {
    'contratos.md' { "# Contratos`n`nPATCH /v1/exemplo produz back, consome front." }
    'spec.md' { "# Spec`n`nREQ-1: exemplo." }
    'plano.md' { "# Plano`n`n- S1: Criar o arquivo`n- S2: Ajustar o arquivo" }
    'review.md' { "# Review`n`n## ALTA`n`nNada.`n`nRESUMO: alta=0 media=0 baixa=0" }
    default { "# $nome" }
  }
  Texto "<!-- arquivo: $nome -->`n$doc`n<!-- fim -->"
} elseif ($entrada -match 'fatia (S\d+)') {
  $s = $Matches[1]
  Set-Content -Path "feito-$s.txt" -Value "ok $s"
  Sai @{ type = "item.completed"; item = @{ id = "item_2"; type = "file_change"; changes = @(@{ path = "feito-$s.txt"; kind = "add" }) } }
  Texto "Fiz a fatia $s."
}
Sai @{ type = "turn.completed"; usage = @{ input_tokens = 10; output_tokens = 5 } }
