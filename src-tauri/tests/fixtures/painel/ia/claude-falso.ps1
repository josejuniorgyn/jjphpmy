# CLI falsa do teste do orquestrador: lê a orientação do stdin e responde no
# formato stream-json do Claude Code. Não acessa a rede.
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$entrada = [Console]::In.ReadToEnd()
function Sai($obj) { [Console]::Out.WriteLine(($obj | ConvertTo-Json -Compress -Depth 8)) }
function Texto($t) { Sai @{ type = "assistant"; message = @{ content = @(@{ type = "text"; text = $t }) } } }

if ($entrada -match '<!-- arquivo: (\S+) -->') {
  $nome = $Matches[1]
  $doc = switch ($nome) {
    'contratos.md' { "# Contratos`n`nPATCH /v1/exemplo produz a, consome b." }
    'spec.md' { "# Spec`n`nREQ-1: exemplo." }
    'plano.md' { "# Plano`n`n- S1: Criar o arquivo`n- S2: Ajustar o arquivo" }
    'review.md' { "# Review`n`n## ALTA`n`nNada.`n`nRESUMO: alta=0 media=0 baixa=1" }
    default { "# $nome" }
  }
  Texto "Vou responder."
  Texto "<!-- arquivo: $nome -->`n$doc`n<!-- fim -->"
} elseif ($entrada -match 'Corrija os problemas') {
  Set-Content -Path "corrigido.txt" -Value "corrigido"
  Texto "Corrigi os problemas do review."
} elseif ($entrada -match 'fatia (S\d+)') {
  $s = $Matches[1]
  Set-Content -Path "feito-$s.txt" -Value "ok $s"
  Sai @{ type = "assistant"; message = @{ content = @(@{ type = "tool_use"; name = "Write"; input = @{ file_path = "feito-$s.txt" } }) } }
  Texto "Fiz a fatia $s."
}
Sai @{ type = "result"; subtype = "success"; is_error = $false; total_cost_usd = 0.01; session_id = "11111111-2222-3333-4444-555555555555"; usage = @{ input_tokens = 10; output_tokens = 5 } }
