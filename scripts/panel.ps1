# The launcher's panel (Launcher.cmd): pick picture, performance, controls and tests, press play.
# It only sets VICTORY_... variables and starts Play-VIctory.cmd, whose defaults stand for everything not shown here.
# Tabs: Imagem, Desempenho, Controles, Experimental (not proven here, amber), Diagnóstico, Pastas (the folders, changeable any time; help;
# the diagnostic text to copy). The folders live in local.cmd (scripts\folders.ps1, shared with setup.ps1).
# A dot after a value marks the panel's default; a row whose choice differs from it says so.
# Choices are kept in %LOCALAPPDATA%\victory\panel.json; each start's variables are written to panel-launch.cmd beside it.
# The game's messages go to %LOCALAPPDATA%\victory\logs\last-run.log (the run before it is not kept).
#   panel.ps1 -Print                     writes the variables of the saved choices, against the launcher's defaults, and stops
#   panel.ps1 -Print -Preset padrao -Set 'dlss=quality,fg=2'   the same, from a preset and overrides (saved choices ignored, nothing saved)
#   panel.ps1 -Shot out.png [-Scale 2] [-OpenTab 3]   draws the panel's own window to a PNG (at 100 % or 200 %) and stops
param([switch]$Print, [string]$Preset, [string]$Set, [string]$Shot, [double]$Scale = 1, [int]$OpenTab = 0)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName PresentationFramework, PresentationCore, WindowsBase, System.Windows.Forms
$root = Split-Path $PSScriptRoot
$home_ = Join-Path $env:LOCALAPPDATA 'victory'
$file = Join-Path $home_ 'panel.json'
[void](New-Item -ItemType Directory -Force $home_)
$pt = 'pt' -in (Get-UICulture).TwoLetterISOLanguageName, (Get-Culture).TwoLetterISOLanguageName
function T([string]$a, [string]$b) { if ($pt) { $a } else { $b } }

# --- the PC
$cards = @(Get-CimInstance Win32_VideoController | Where-Object { $_.PNPDeviceID -like 'PCI*' } | ForEach-Object { $_.Name })
# Hardware GPU scheduling is off only when Windows says so (HwSchMode 1). Newer Windows leaves the value out while the
# setting is on, so a missing value is not "off"; Streamline still checks it at start and logs it when it is not.
$hags = (Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\GraphicsDrivers' -ErrorAction SilentlyContinue).HwSchMode -ne 1
# A release package has no NGX linked: DLSS goes through Streamline for every console.
$prebuilt = Test-Path (Join-Path $root 'target\release\PREBUILT')
. (Join-Path $PSScriptRoot 'folders.ps1')
function Local([string]$name) { Local-Get $name }
function Find-Sdk {
    @((Join-Path $root 'nvidia-sdk\Streamline\bin\x64'), (Join-Path $home_ 'nvidia-sdk\Streamline\bin\x64')) |
        Where-Object { Test-Path (Join-Path $_ 'sl.dlss.dll') } | Select-Object -First 1
}
$sdk = Find-Sdk
# A release package keeps data and cache under the player's profile; the launcher's own default is a developer's D: drive.
if ($prebuilt -and -not ($Print -or $Preset -or $Set -or $Shot)) {
    foreach ($f in $script:Folders) { if ($f.kind -in 'data', 'cache' -and -not (Local-Get $f.key)) { Local-Set $f.key (Folder-Default $f) } }
}

# --- the choices: id, tab, label, then value | name | what is known of it. The first value is the default, unless 'first' names another.
# A note starting with '!' is amber: not proven here. One starting with '$' says what the choice costs in frame rate.
# Tabs: 0 Imagem, 1 Desempenho, 2 Controles, 3 Experimental, 4 Diagnóstico, 5 Pastas (not made of options).
$options = @(
    @{ id = 'console'; tab = 0; label = (T 'Console' 'Console'); values = @(
        @('series-s', 'Series S', (T 'O perfil medido: o mais leve, cena em 1080p.' 'The measured profile: the lightest, a 1080p picture.')),
        @('series-x', 'Series X', (T '!Imagem maior e mais pesada. Pouco rodado nesta linha.' '!A bigger, heavier picture. Little run on this line.'))) }
    @{ id = 'res'; tab = 0; label = (T 'Resolução' 'Resolution'); values = @(
        @('1080', '1920×1080', (T 'A saída do Series S, esticada até a janela.' 'The Series S output, stretched to the window.')),
        @('1440', '2560×1440', (T '!Saída 1440p do Series X.' '!Series X at 1440p.')),
        @('3440x1440', '3440×1440', (T '!Ultrawide 21:9; a interface fica em 16:9 no meio.' '!Ultrawide 21:9; the interface stays 16:9 in the middle.')),
        @('5120x1440', '5120×1440', (T '!Super ultrawide 32:9.' '!Super ultrawide 32:9.')),
        @('4k', '3840×2160', (T '!A saída original do Series X: muito pesada.' '!The stock Series X output: very heavy.'))) }
    @{ id = 'dlss'; tab = 0; label = 'DLSS'; values = @(
        @('performance', 'Performance', (T 'Metade da resolução por eixo. O padrão medido.' 'Half the size per axis. The measured default.')),
        @('balanced', 'Balanced', (T '59% da resolução por eixo.' '59% of the size per axis.')),
        @('quality', 'Quality', (T '$Mais nítido (67% por eixo) e mais pesado para a placa.' '$Sharper (67% per axis) and heavier for the card.')),
        @('dlaa', 'DLAA', (T '$Resolução cheia: o mais nítido e o mais pesado.' '$Full size: the sharpest and the heaviest.')),
        @('ultra', 'Ultra Perf', (T 'Um terço da resolução: o mais leve e o mais borrado.' 'A third of the size: the lightest and softest.')),
        @('off', (T 'Desligado' 'Off'), (T '$O FSR do próprio jogo: cerca de 7 ms por quadro mais lento.' '$The title''s own FSR: some 7 ms a frame slower.'))) }
    @{ id = 'model'; tab = 0; label = (T 'Modelo do DLSS' 'DLSS model'); values = @(
        @('', (T 'Padrão' 'Default'), (T 'O que a NVIDIA escolhe para o modo.' 'What NVIDIA picks for the mode.')),
        @('k', 'K', (T '!Transformer. Ainda sem comparação de imagem aqui.' '!Transformer. No picture comparison here yet.')),
        @('j', 'J', (T '!Transformer, mais estável e mais suave. Sem comparação aqui.' '!Transformer, steadier and softer. No comparison here.')),
        @('m', 'M', (T '!Segunda geração do Transformer. Sem comparação aqui.' '!Second generation transformer. No comparison here.')),
        @('l', 'L', (T '!Segunda geração, para Ultra Performance. Sem comparação aqui.' '!Second generation, for Ultra Performance. No comparison here.'))) }
    @{ id = 'mip'; tab = 0; label = (T 'Nitidez das texturas' 'Texture sharpness'); values = @(
        @('', (T 'Do jogo' 'The title''s'), (T 'As texturas leem no ajuste original do jogo.' 'Textures are read as the title sets them.')),
        @('auto', (T 'Pelo DLSS' 'By DLSS'), (T '!Texturas mais nítidas que o DLSS refina, pela escala do modo. Ainda sem comparação de imagem.' '!Sharper textures for DLSS to resolve, by the mode''s scale. No picture comparison yet.'))) }
    @{ id = 'aniso'; tab = 0; label = (T 'Filtro anisotrópico' 'Anisotropic filtering'); values = @(
        @('', (T 'Do jogo' 'The title''s'), (T 'Os filtros originais do jogo.' 'The title''s own filters.')),
        @('4', '4×', (T '!Texturas em ângulo (chão, paredes) mais nítidas. Sem prova e sem medida de custo.' '!Sharper textures at an angle (ground, walls). Unproven, cost not measured.')),
        @('8', '8×', (T '!Como 4×, com mais amostras. Sem prova.' '!Like 4×, with more samples. Unproven.')),
        @('16', '16×', (T '!O máximo. Sem prova; pode custar placa.' '!The most. Unproven; may cost card time.'))) }
    @{ id = 'light'; tab = 0; label = (T 'Luz indireta estimada' 'Light estimate'); values = @(
        @('1.5', (T 'Forte' 'Strong'), (T 'Perto do console em interiores.' 'Near the console indoors.')),
        @('1', (T 'Média' 'Medium'), (T 'Mais contraste.' 'More contrast.')), @('0.8', (T 'Fraca' 'Weak'), (T 'Interiores bem escuros.' 'Very dark indoors.'))) }
    @{ id = 'hdr'; tab = 0; label = 'HDR10'; values = @(
        @('', (T 'Desligado' 'Off'), 'SDR.'), @('1', (T 'Ligado' 'On'), (T '!O HDR do Windows precisa estar ligado.' '!Windows HDR has to be on.'))) }
    @{ id = 'screen'; tab = 0; label = (T 'Janela' 'Window'); values = @(
        @('1', 'Borderless', (T 'Sem borda, do tamanho do monitor principal.' 'No border, the size of the main monitor.')),
        @('0', (T 'Janela' 'Windowed'), (T 'Janela normal.' 'A plain window.'))) }
    @{ id = 'aspect'; tab = 0; label = (T 'Proporção' 'Shape'); values = @(
        @('1', (T 'Manter' 'Keep'), (T 'Imagem sem distorção; barras pretas se o monitor for mais largo.' 'No distortion; black bars where the screen is wider.')),
        @('0', (T 'Esticar' 'Stretch'), (T 'Enche a tela e distorce em monitor ultrawide.' 'Fills the screen and distorts on an ultrawide.'))) }
    @{ id = 'cap'; tab = 1; label = (T 'Limite de FPS' 'Frame rate cap'); values = @(
        @('16.667', '60', (T 'O ritmo medido.' 'The measured pace.')), @('33.333', '30', (T 'O ritmo do jogo no console.' 'The title''s own pace.')),
        @('8.333', '120', (T '!Sem ganho em cena pesada.' '!No gain in a heavy scene.'))) }
    @{ id = 'fg'; tab = 1; label = (T 'Geração de quadros' 'Frame generation'); values = @(
        @('0', (T 'Desligada' 'Off'), (T 'Só quadros de verdade.' 'Rendered frames only.')),
        @('2', '2×', (T '$Dobra os quadros mostrados com o jogo em foco; a resposta do controle não melhora.' '$Shows twice the frames while the game has the focus; the response does not improve.')),
        @('3', '3×', (T '!Precisa de RTX 50.' '!Needs an RTX 50.')), @('4', '4×', (T '!Precisa de RTX 50.' '!Needs an RTX 50.'))) }
    @{ id = 'fgui'; tab = 1; label = (T 'Interface com geração de quadros' 'Interface with frame generation'); values = @(
        @('1', (T 'Tamanho da tela' 'Screen size'), (T 'A interface é redesenhada no tamanho da tela: sem aviso de tamanho.' 'The interface is drawn again at screen size: no size warning.')),
        @('0', (T 'Do jogo' 'The title''s'), (T '!A interface fica no tamanho do jogo; o DLSS pode reclamar.' '!The interface keeps the title''s size; DLSS may complain.'))) }
    @{ id = 'lod'; tab = 1; label = (T 'Detalhe ao longe' 'Far detail'); values = @(
        @('0.3', (T 'Curto' 'Short'), (T 'O padrão medido: cerca de 1,6 ms a menos no p95 que Metade.' 'The measured default: some 1.6 ms less at p95 than Half.')),
        @('0.5', (T 'Metade' 'Half'), (T 'Cerca de 3 ms a menos por quadro que o jogo cheio.' 'Some 3 ms a frame less than the full title.')),
        @('0.75', '75%', (T 'Entre os dois.' 'In between.')), @('1', (T 'Cheio' 'Full'), (T '$A distância do próprio jogo: mais geometria ao longe, mais placa.' '$The title''s own distance: more far geometry, more of the card.'))) }
    @{ id = 'card'; tab = 1; label = (T 'Placa de vídeo' 'Graphics card'); values = @(
        , @('', (T 'Automática' 'Automatic'), (T 'A primeira que o Windows lista.' 'The first one Windows lists.'))) + @($cards | ForEach-Object {
            , @($_, ($_ -replace 'NVIDIA GeForce |\(TM\)|AMD Radeon RX ', ''), $_) }) }
    @{ id = 'prompts'; tab = 2; label = (T 'Botões na tela' 'Button prompts'); values = @(
        @('auto', (T 'Automático' 'Automatic'), (T 'Segue o último controle usado.' 'Follows the device last used.')),
        @('xbox', 'Xbox', 'A B X Y'), @('ps', 'PlayStation', '✕ ○ □ △'), @('keys', (T 'Teclado' 'Keyboard'), (T 'Teclas.' 'Keys.'))) }
    @{ id = 'mouse'; tab = 2; label = (T 'Mouse na câmera' 'Mouse look'); values = @(
        @('1', (T 'Ligado' 'On'), (T 'O mouse vira a câmera; Alt solta o cursor.' 'The mouse turns the camera; Alt frees the cursor.')), @('0', (T 'Desligado' 'Off'), (T 'Mouse livre.' 'The mouse is free.'))) }
    @{ id = 'sens'; tab = 2; first = '3'; label = (T 'Sensibilidade' 'Sensitivity'); values = @(
        @('1', '1', (T 'Lenta.' 'Slow.')), @('2', '2', ''), @('3', '3', (T 'O padrão.' 'The default.')), @('4', '4', ''), @('5', '5', (T 'Rápida.' 'Fast.'))) }
    @{ id = 'inverty'; tab = 2; label = (T 'Inverter eixo Y' 'Invert Y'); values = @(@('', (T 'Não' 'No'), ''), @('1', (T 'Sim' 'Yes'), '')) }
    @{ id = 'rt'; tab = 3; label = 'Ray tracing'; values = @(
        @('0', (T 'Desligado' 'Off'), (T 'Uma estimativa faz a luz indireta.' 'An estimate stands in for the indirect light.')),
        @('1', (T 'Do jogo' 'The title''s'), (T '!Lento, e interiores saem escuros.' '!Slow, and interiors come out dark.')),
        @('native', (T 'Nativo' 'Native'), (T '!Nunca testado de ponta a ponta: pode fechar o jogo.' '!Never run end to end: may end the game.'))) }
    @{ id = 'reflex'; tab = 3; label = 'NVIDIA Reflex'; values = @(
        @('', (T 'Desligado' 'Off'), ''), @('on', (T 'Ligado' 'On'), (T '!Sem teste: precisa do DLSS pelo Streamline (Series X).' '!Untested: needs DLSS through Streamline (Series X).')),
        @('boost', 'Boost', (T '!Sem teste: o mesmo, mais o modo Boost.' '!Untested: the same, plus Boost.'))) }
    @{ id = 'tudo'; tab = 3; label = (T 'Conjunto não rodado' 'Not-yet-run set'); values = @(
        @('', (T 'Desligado' 'Off'), (T 'Só o que já foi medido.' 'Only what has been measured.')),
        @('1', (T 'Ligado' 'On'), (T '!Tudo o que foi compilado e ainda não rodou no jogo, junto. Se algo quebrar, não se sabe qual.' '!All that was compiled and not yet run in the game, together. If something breaks, which one is unknown.'))) }
    @{ id = 'fps'; tab = 4; label = (T 'Contador de FPS' 'FPS counter'); values = @(
        @('2', (T 'Translúcido' 'Clear'), (T 'Só o número, no canto superior direito.' 'Only the number, in the top right corner.')),
        @('1', (T 'Caixa' 'Box'), (T 'Caixa preta à esquerda, com o que está carregando.' 'A black box at the left, with what is loading.')),
        @('0', (T 'Desligado' 'Off'), (T 'F3 ainda abre o painel completo.' 'F3 still opens the full panel.'))) }
    @{ id = 'stats'; tab = 4; label = (T 'Painel de números' 'Numbers panel'); values = @(
        @('', (T 'Escondido' 'Hidden'), (T 'F3 abre e fecha durante o jogo.' 'F3 opens and closes it in the game.')),
        @('1', (T 'Aberto' 'Open'), (T 'Os números da corrida sobre a imagem desde o começo.' 'The run''s numbers over the picture from the start.'))) }
    @{ id = 'log'; tab = 4; label = (T 'Janela de log' 'Log window'); values = @(
        @('1', (T 'Mostrar' 'Show'), (T 'Terminal com cores: FPS e avisos ao vivo.' 'A coloured terminal: frame rate and warnings.')), @('0', (T 'Minimizada' 'Minimised'), (T 'O terminal abre minimizado.' 'The terminal opens minimised.'))) }
)
$tabNames = (T 'Imagem' 'Picture'), (T 'Desempenho' 'Performance'), (T 'Controles' 'Controls'), (T 'Experimental' 'Experimental'), (T 'Diagnóstico' 'Diagnostics'), (T 'Pastas' 'Folders')
$tabIntro = '', '', '', (T 'Sem prova nesta linha: podem piorar a imagem, perder desempenho ou fechar o jogo.' 'Not proven on this line: they may worsen the picture, cost frames or end the game.'),
    (T 'Para achar defeitos e medir. Não mudam a imagem.' 'To find faults and measure. They do not change the picture.'),
    (T 'As pastas podem ser trocadas quando quiser. Trocar uma pasta não apaga nada.' 'You can change the folders any time. Changing a folder deletes nothing.')
# One plain line for each choice: it shows when the pointer rests on the row.
$tips = @{
    console = (T 'Qual console o jogo imita. O Series S é o mais leve e o mais testado.' 'Which console the game imitates. Series S is the lightest and the most tested.')
    res = (T 'Tamanho da imagem de saída. No Series S só existe 1080p.' 'Size of the output picture. Series S only has 1080p.')
    dlss = (T 'Desenha em tamanho menor e amplia com a IA da NVIDIA, para ganhar FPS. Performance é o mais leve.' 'Draws smaller and enlarges with NVIDIA''s AI to gain FPS. Performance is the lightest.')
    model = (T 'Versão da IA do DLSS. Deixe em Padrão se não tiver certeza.' 'Version of the DLSS AI. Leave it on Default if unsure.')
    mip = (T 'Deixa as texturas mais nítidas quando o DLSS está ligado. Experimental.' 'Sharper textures when DLSS is on. Experimental.')
    aniso = (T 'Melhora texturas vistas de lado, como o chão. Experimental.' 'Improves textures seen from the side, like the ground. Experimental.')
    light = (T 'Quão clara é a luz que rebate dentro dos prédios.' 'How bright the bounced light is indoors.')
    hdr = (T 'Cores e brilho de HDR. Só ligue se o HDR do Windows estiver ligado.' 'HDR colours and brightness. Only turn on if Windows HDR is on.')
    screen = (T 'Tela cheia sem borda, ou uma janela comum.' 'Full screen with no border, or a plain window.')
    aspect = (T 'Manter evita imagem esticada em monitor largo (aparecem barras pretas).' 'Keep avoids a stretched picture on a wide monitor (black bars show).')
    cap = (T 'Máximo de quadros por segundo. 60 é o ritmo medido.' 'Most frames a second. 60 is the measured pace.')
    fg = (T 'Cria quadros extras com IA. Precisa de RTX 40 ou mais nova; não melhora a resposta do controle.' 'Makes extra frames with AI. Needs an RTX 40 or newer; does not improve control response.')
    fgui = (T 'Como a interface é desenhada com a geração de quadros ligada.' 'How the interface is drawn with frame generation on.')
    lod = (T 'Até onde o jogo desenha coisas distantes. Mais curto dá mais FPS.' 'How far the game draws distant things. Shorter gives more FPS.')
    card = (T 'Qual placa de vídeo roda o jogo. Automática serve para quase todos.' 'Which graphics card runs the game. Automatic suits almost everyone.')
    prompts = (T 'Quais botões aparecem nos avisos da tela: Xbox, PlayStation ou teclado.' 'Which buttons show in on-screen prompts: Xbox, PlayStation or keyboard.')
    mouse = (T 'Usar o mouse para mexer a câmera.' 'Use the mouse to move the camera.')
    sens = (T 'Velocidade da câmera com o mouse.' 'Camera speed with the mouse.')
    inverty = (T 'Inverte cima e baixo na câmera.' 'Swaps up and down on the camera.')
    rt = (T 'Ray tracing do jogo. Ainda não funciona direito: deixe desligado.' 'The game''s ray tracing. It does not work properly yet: leave it off.')
    reflex = (T 'Reduz o atraso entre o controle e a tela. Sem teste ainda.' 'Cuts the delay between the controller and the screen. Untested.')
    tudo = (T 'Liga de uma vez tudo o que ainda não foi testado. Só para quem quer ajudar a testar.' 'Turns on everything not yet tested, together. Only for those who want to help test.')
    fps = (T 'Mostra quantos quadros por segundo o jogo faz.' 'Shows how many frames a second the game makes.')
    stats = (T 'Mostra números técnicos sobre a imagem. F3 abre e fecha dentro do jogo.' 'Shows technical numbers over the picture. F3 opens and closes it in the game.')
    log = (T 'Mostrar abre uma janela com as mensagens do jogo. Minimizada deixa a janela na barra de tarefas. As mensagens são guardadas nos dois casos.' 'Show opens a window with the game''s messages. Minimised keeps the window in the taskbar. The messages are kept either way.')
}
function Def($o) { if ($o.first) { $o.first } else { $o.values[0][0] } }
# A preset is the default of every picture and speed choice, then its own changes. The card, window, HDR and controls stay as they are.
$presetIds = 'console', 'res', 'dlss', 'model', 'mip', 'aniso', 'light', 'cap', 'fg', 'fgui', 'lod', 'rt', 'reflex', 'tudo'
function PresetSet([hashtable]$over) {
    $h = @{}
    foreach ($o in $options) { if ($o.id -in $presetIds) { $h[$o.id] = Def $o } }
    foreach ($k in $over.Keys) { $h[$k] = $over[$k] }
    $h
}
$presets = @(
    @{ id = 'padrao'; name = (T 'Padrão' 'Default'); note = (T 'O perfil medido: 60 FPS, Series S, DLSS Performance' 'The measured profile: 60 FPS, Series S, DLSS Performance'); set = (PresetSet @{}) }
    @{ id = 'qualidade'; name = (T 'Qualidade' 'Quality'); note = (T '!DLSS Quality, detalhe cheio ao longe, texturas mais nítidas (sem prova ainda): mais pesado' '!DLSS Quality, full far detail, sharper textures (unproven): heavier'); set = (PresetSet @{ dlss = 'quality'; lod = '1'; mip = 'auto'; aniso = '16' }) }
    @{ id = 'desempenho'; name = (T 'Desempenho' 'Performance'); note = (T 'O padrão com geração de quadros 2× (RTX 40 ou mais nova)' 'The default with 2× frame generation (RTX 40 or newer)'); set = (PresetSet @{ fg = '2' }) }
    @{ id = 'ultrawide'; name = 'Ultrawide'; note = (T 'Series X em 21:9 de verdade: cerca de 21 fps' 'Series X at a true 21:9: some 21 fps'); set = (PresetSet @{ console = 'series-x'; res = '3440x1440'; lod = '0.5' }) }
)

$now = @{}
foreach ($o in $options) { $now[$o.id] = Def $o }
$fresh = $Preset -or $Set -or $Shot   # a dry run or a picture of the window starts from the defaults, not from the saved choices
if (-not $fresh -and (Test-Path $file)) {
    try {
        $saved = Get-Content $file -Raw -Encoding UTF8 | ConvertFrom-Json
        foreach ($o in $options) { $v = $saved.($o.id); if ($null -ne $v -and @($o.values | ForEach-Object { $_[0] }) -contains "$v") { $now[$o.id] = "$v" } }
        if ($saved._zoom -ge 1 -and $saved._zoom -le 3) { $now._zoom = [double]$saved._zoom }
    } catch { }
}
if ($Preset) {
    $pr = @($presets | Where-Object { $_.id -eq $Preset })[0]
    if (-not $pr) { throw "-Preset: one of $(($presets | ForEach-Object { $_.id }) -join ', ')" }
    foreach ($k in $pr.set.Keys) { $now[$k] = $pr.set[$k] }
}
if ($Set) {
    foreach ($kv in $Set -split ',') {
        $k, $v = $kv -split '=', 2
        $o = @($options | Where-Object { $_.id -eq $k.Trim() })[0]
        if (-not $o) { throw "-Set: no choice named '$k'" }
        if (@($o.values | ForEach-Object { $_[0] }) -notcontains $v) { throw "-Set: '$v' is not a value of '$k'" }
        $now[$o.id] = $v
    }
}

# Why a value cannot be picked now ('' : it can).
function Why([string]$id, [string]$v) {
    $card = if ($now.card) { $now.card } else { @($cards | Where-Object { $_ -like 'NVIDIA*' }) + $cards | Select-Object -First 1 }
    $rtx = $card -match 'RTX'
    $x = $now.console -eq 'series-x'
    switch ($id) {
        'res' {
            if ($x -and $v -eq '1080') { return (T 'O Series X não tem saída 1080p.' 'Series X has no 1080p output.') }
            if (-not $x -and $v -ne '1080') { return (T 'Só no Series X.' 'Series X only.') }
        }
        'dlss' { if ($v -ne 'off' -and -not $rtx) { return (T 'Precisa de uma NVIDIA RTX.' 'Needs an NVIDIA RTX.') }
            if ($v -eq 'ultra' -and $x) { return (T 'Só no Series S.' 'Series S only.') } }
        'model' { if ($v -and $now.dlss -eq 'off') { return (T 'Com o DLSS ligado.' 'With DLSS on.') } }
        'fg' {
            if ($v -eq '0') { return '' }
            if ($now.dlss -eq 'off') { return (T 'Precisa do DLSS ligado.' 'Needs DLSS on.') }
            if ($card -notmatch 'RTX (PRO )?[45]0') { return (T 'Precisa de RTX 40 ou mais nova.' 'Needs an RTX 40 or newer.') }
            if (-not $hags) { return (T 'Ligue o agendamento de GPU por hardware no Windows.' 'Turn on hardware-accelerated GPU scheduling in Windows.') }
            if ($v -gt '2' -and $card -notmatch 'RTX 50') { return (T 'Precisa de RTX 50.' 'Needs an RTX 50.') }
        }
        'fgui' {
            if ($x) { return (T 'Só no Series S.' 'Series S only.') }
            if ($now.fg -eq '0') { return (T 'Com a geração de quadros ligada.' 'With frame generation on.') }
        }
        'mip' { if ($v -and $now.dlss -eq 'off') { return (T 'Com o DLSS ligado.' 'With DLSS on.') } }
        'reflex' { if ($v -and (-not $x -or $now.dlss -eq 'off')) { return (T 'Só no Series X, com o DLSS ligado.' 'Series X with DLSS on only.') } }
        'aspect' { if ($now.screen -eq '0' -and $v -eq '0') { return (T 'Só em borderless.' 'Borderless only.') } }
        'sens' { if ($now.mouse -eq '0') { return (T 'Com o mouse ligado.' 'With mouse look on.') } }
    }
    ''
}
# Picks the first value that can be, where the one picked no longer can.
function Settle {
    foreach ($o in $options) {
        if (Why $o.id $now[$o.id]) {
            $ok = @($o.values | Where-Object { -not (Why $o.id $_[0]) })
            if ($ok) { $now[$o.id] = $ok[0][0] }
        }
    }
}
# The variables of the choices.
function Vars {
    $e = [ordered]@{
        VICTORY_CONSOLE = $now.console; VICTORY_FULLSCREEN = $now.screen; VICTORY_KEEP_ASPECT = $now.aspect; VICTORY_FRAME_INTERVAL_MS = $now.cap
        VICTORY_AMBIENT = $now.light; VICTORY_LOD_SCALE = $now.lod; VICTORY_PROMPTS = $now.prompts
        VICTORY_MOUSE = $now.mouse; VICTORY_MOUSE_SENS = $now.sens; VICTORY_FPS_LINE = $now.fps
        VICTORY_LOG = 'warn,victory_gpu::frames=info'
    }
    if ($now.inverty) { $e.VICTORY_MOUSE_INVERT_Y = '1' }
    if ($now.card) { $e.VICTORY_ADAPTER = $now.card }
    if ($now.hdr) { $e.VICTORY_HDR = '1' }
    # texture quality (claude/quality-free, sampler.rs): auto takes the bias from VICTORY_DLSS_MODE; the anisotropy is a sample count
    if ($now.mip) { $e.VICTORY_UPSCALE_MIP_BIAS = $now.mip }
    if ($now.aniso) { $e.VICTORY_FORCE_ANISO = $now.aniso }
    if ($now.stats) { $e.VICTORY_PANEL = '1' }
    if ($now.tudo) { $e.VICTORY_TUDO = '1' }
    if ($now.reflex -and $now.console -eq 'series-x' -and $now.dlss -ne 'off') { $e.VICTORY_REFLEX = $now.reflex }
    if ($now.rt -eq '1') { $e.VICTORY_BVH_BUILDER = '1' }
    if ($now.rt -eq 'native') { $e.VICTORY_RT_NATIVE = '1'; $e.VICTORY_BVH_BUILDER = '1' }
    if ($now.model) { $e.VICTORY_DLSS_PRESET = $now.model }
    $x = $now.console -eq 'series-x'
    if ($x) {
        # Series X: DLSS and frame generation go through Streamline, which the 1440p and wide pictures are made with.
        if ($now.res -ne '4k') { $e.VICTORY_NATIVE_1440P = '1' }
        if ($now.res -like '*x1440') { $e.VICTORY_DISPLAY_WIDE = $now.res }
        if ($now.dlss -ne 'off') {
            $e.VICTORY_DLSS = '1'; $e.VICTORY_DLSS_MODE = $now.dlss
            if ($sdk) { $e.VICTORY_STREAMLINE_DIR = $sdk }
            # (without frame generation Streamline has to be shown the presents, or it says it saw none)
            if ($now.fg -ne '0') { $e.VICTORY_FRAMEGEN = '1'; $e.VICTORY_FRAMEGEN_X = $now.fg } else { $e.VICTORY_STREAMLINE_PRESENT = '1' }
        }
    } elseif ($prebuilt -and $now.dlss -ne 'off') {
        $e.VICTORY_DLSS = '1'; $e.VICTORY_DLSS_MODE = $now.dlss
        if ($sdk) { $e.VICTORY_STREAMLINE_DIR = $sdk }
    } elseif ($now.dlss -ne 'off') {
        $e.VICTORY_DLSS = 'ngx'; $e.VICTORY_DLSS_MODE = $now.dlss
        if ($now.fg -ne '0') { $e.VICTORY_FRAME_GEN = '1'; $e.VICTORY_FRAME_GEN_FRAMES = "$([int]$now.fg - 1)"; $e.VICTORY_FRAME_GEN_UI = $now.fgui }
    }
    if ($now.dlss -eq 'off') { $e.VICTORY_DLSS = '0' }
    $e
}
Settle
if ($Print) {
    # The launcher's own defaults (Play-VIctory.cmd, unconditional lines): a variable the panel sets to something else is shown with them.
    $def = @{}
    foreach ($l in [IO.File]::ReadAllLines("$root\Play-VIctory.cmd")) {
        $m = [regex]::Match($l, '^\s*if not defined (VICTORY_\w+) set "\1=([^"]*)"')
        if ($m.Success) { $def[$m.Groups[1].Value] = $m.Groups[2].Value }
    }
    foreach ($kv in (Vars).GetEnumerator()) {
        $d = $def[$kv.Key]
        "$($kv.Key)=$($kv.Value)" + $(if ($null -ne $d -and $d -ne $kv.Value) { "    # launcher default: $d" })
    }
    return
}

# --- the window
[xml]$xaml = @'
<Window xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml"
  Title="Butuca's Build" Width="1120" Height="760" MinWidth="960" MinHeight="640" WindowStartupLocation="CenterScreen" Background="#09090B"
  Foreground="#F4F3EF" FontFamily="Bahnschrift, Segoe UI" FontSize="14" UseLayoutRounding="True" TextOptions.TextFormattingMode="Display"
  WindowStyle="None" ResizeMode="CanResize">
  <WindowChrome.WindowChrome><WindowChrome CaptionHeight="52" ResizeBorderThickness="6" GlassFrameThickness="0" CornerRadius="0"/></WindowChrome.WindowChrome>
  <Window.Resources>
    <Style x:Key="Seg" TargetType="RadioButton">
      <Setter Property="Foreground" Value="#C7CAD1"/><Setter Property="Cursor" Value="Hand"/><Setter Property="Margin" Value="0,0,6,6"/>
      <Setter Property="ToolTipService.ShowOnDisabled" Value="True"/>
      <Setter Property="Template"><Setter.Value><ControlTemplate TargetType="RadioButton">
        <Border x:Name="b" Background="#15161A" BorderBrush="#26282E" BorderThickness="1" CornerRadius="3" Padding="14,8"><ContentPresenter/></Border>
        <ControlTemplate.Triggers>
          <Trigger Property="IsMouseOver" Value="True"><Setter TargetName="b" Property="BorderBrush" Value="#FF7745"/></Trigger>
          <Trigger Property="IsKeyboardFocused" Value="True"><Setter TargetName="b" Property="BorderBrush" Value="#FFB067"/></Trigger>
          <Trigger Property="IsChecked" Value="True"><Setter TargetName="b" Property="Background" Value="#FF5A1F"/><Setter TargetName="b" Property="BorderBrush" Value="#FF5A1F"/><Setter Property="Foreground" Value="#0B0B0D"/></Trigger>
          <Trigger Property="IsEnabled" Value="False"><Setter TargetName="b" Property="Opacity" Value="0.32"/></Trigger>
        </ControlTemplate.Triggers></ControlTemplate></Setter.Value></Setter>
    </Style>
    <Style x:Key="Tab" TargetType="RadioButton">
      <Setter Property="Foreground" Value="#8B929E"/><Setter Property="FontSize" Value="16"/><Setter Property="Cursor" Value="Hand"/><Setter Property="Margin" Value="0,0,22,0"/>
      <Setter Property="Template"><Setter.Value><ControlTemplate TargetType="RadioButton">
        <Border x:Name="b" Background="Transparent" BorderBrush="Transparent" BorderThickness="0,0,0,2" Padding="0,6"><ContentPresenter/></Border>
        <ControlTemplate.Triggers>
          <Trigger Property="IsMouseOver" Value="True"><Setter Property="Foreground" Value="#F4F3EF"/></Trigger>
          <Trigger Property="IsChecked" Value="True"><Setter Property="Foreground" Value="#F4F3EF"/><Setter TargetName="b" Property="BorderBrush" Value="#FF5A1F"/></Trigger>
        </ControlTemplate.Triggers></ControlTemplate></Setter.Value></Setter>
    </Style>
    <Style x:Key="Card" TargetType="Button">
      <Setter Property="Foreground" Value="#F4F3EF"/><Setter Property="Cursor" Value="Hand"/><Setter Property="HorizontalContentAlignment" Value="Left"/><Setter Property="Margin" Value="0,0,0,8"/>
      <Setter Property="Template"><Setter.Value><ControlTemplate TargetType="Button">
        <Border x:Name="b" Background="#111215" BorderBrush="{TemplateBinding BorderBrush}" BorderThickness="3,0,0,0" Padding="14,10"><ContentPresenter/></Border>
        <ControlTemplate.Triggers><Trigger Property="IsMouseOver" Value="True"><Setter TargetName="b" Property="Background" Value="#1C1411"/></Trigger>
          <Trigger Property="IsKeyboardFocused" Value="True"><Setter TargetName="b" Property="Background" Value="#1C1411"/></Trigger></ControlTemplate.Triggers></ControlTemplate></Setter.Value></Setter>
    </Style>
    <Style x:Key="Play" TargetType="Button">
      <Setter Property="Foreground" Value="#0B0B0D"/><Setter Property="FontSize" Value="26"/><Setter Property="FontWeight" Value="Bold"/><Setter Property="Cursor" Value="Hand"/>
      <Setter Property="Template"><Setter.Value><ControlTemplate TargetType="Button">
        <Border x:Name="b" Background="#FF5A1F" CornerRadius="3"><ContentPresenter HorizontalAlignment="Center" VerticalAlignment="Center"/></Border>
        <ControlTemplate.Triggers><Trigger Property="IsMouseOver" Value="True"><Setter TargetName="b" Property="Background" Value="#FF7745"/></Trigger>
          <Trigger Property="IsKeyboardFocused" Value="True"><Setter TargetName="b" Property="Background" Value="#FF7745"/></Trigger>
          <Trigger Property="IsEnabled" Value="False"><Setter TargetName="b" Property="Background" Value="#26282E"/><Setter Property="Foreground" Value="#8B929E"/></Trigger></ControlTemplate.Triggers></ControlTemplate></Setter.Value></Setter>
    </Style>
    <Style x:Key="Chrome" TargetType="Button">
      <Setter Property="Foreground" Value="#8B929E"/><Setter Property="Width" Value="46"/><Setter Property="FontFamily" Value="Segoe MDL2 Assets"/><Setter Property="FontSize" Value="10"/>
      <Setter Property="WindowChrome.IsHitTestVisibleInChrome" Value="True"/>
      <Setter Property="Template"><Setter.Value><ControlTemplate TargetType="Button">
        <Border x:Name="b" Background="Transparent"><ContentPresenter HorizontalAlignment="Center" VerticalAlignment="Center"/></Border>
        <ControlTemplate.Triggers><Trigger Property="IsMouseOver" Value="True"><Setter TargetName="b" Property="Background" Value="#26282E"/></Trigger></ControlTemplate.Triggers></ControlTemplate></Setter.Value></Setter>
    </Style>
    <Style x:Key="Act" TargetType="Button">
      <Setter Property="Foreground" Value="#F4F3EF"/><Setter Property="Cursor" Value="Hand"/><Setter Property="Margin" Value="0,0,8,6"/>
      <Setter Property="Template"><Setter.Value><ControlTemplate TargetType="Button">
        <Border x:Name="b" Background="#15161A" BorderBrush="#3A3D45" BorderThickness="1" CornerRadius="3" Padding="14,7"><ContentPresenter/></Border>
        <ControlTemplate.Triggers>
          <Trigger Property="IsMouseOver" Value="True"><Setter TargetName="b" Property="BorderBrush" Value="#FF7745"/></Trigger>
          <Trigger Property="IsKeyboardFocused" Value="True"><Setter TargetName="b" Property="BorderBrush" Value="#FFB067"/></Trigger>
          <Trigger Property="IsEnabled" Value="False"><Setter TargetName="b" Property="Opacity" Value="0.32"/></Trigger>
        </ControlTemplate.Triggers></ControlTemplate></Setter.Value></Setter>
    </Style>
    <Style TargetType="ToolTip"><Setter Property="Background" Value="#1C1411"/><Setter Property="Foreground" Value="#F4F3EF"/><Setter Property="BorderBrush" Value="#FF5A1F"/></Style>
    <Style TargetType="ScrollBar"><Setter Property="Width" Value="6"/><Setter Property="Background" Value="Transparent"/>
      <Setter Property="Template"><Setter.Value><ControlTemplate TargetType="ScrollBar"><Track x:Name="PART_Track" IsDirectionReversed="True"><Track.Thumb><Thumb><Thumb.Template><ControlTemplate TargetType="Thumb"><Border Background="#2C2F36" CornerRadius="3"/></ControlTemplate></Thumb.Template></Thumb></Track.Thumb></Track></ControlTemplate></Setter.Value></Setter></Style>
  </Window.Resources>
  <Border BorderBrush="#26282E" BorderThickness="1" Background="#09090B">
  <Grid x:Name="Root">
    <Grid.LayoutTransform><ScaleTransform x:Name="Zoom"/></Grid.LayoutTransform>
    <Grid.ColumnDefinitions><ColumnDefinition Width="330"/><ColumnDefinition Width="*"/></Grid.ColumnDefinitions>
    <Border Grid.Column="0" BorderBrush="#1B1C20" BorderThickness="0,0,1,0">
      <Border.Background><RadialGradientBrush Center="0.15,0.02" GradientOrigin="0.15,0.02" RadiusX="1.3" RadiusY="0.7"><GradientStop Color="#3A160A" Offset="0"/><GradientStop Color="#0D0B0B" Offset="0.75"/><GradientStop Color="#09090B" Offset="1"/></RadialGradientBrush></Border.Background>
      <DockPanel Margin="26,26,26,24" LastChildFill="True">
        <StackPanel DockPanel.Dock="Top">
          <TextBlock Text="BUTUCA'S" FontSize="46" FontWeight="Bold" LineHeight="44" LineStackingStrategy="BlockLineHeight"/>
          <TextBlock Text="BUILD" FontSize="46" FontWeight="Bold" Foreground="#FF5A1F" LineHeight="44" LineStackingStrategy="BlockLineHeight"/>
          <TextBlock x:Name="PresetsTitle" Foreground="#8B929E" Margin="0,24,0,10"/>
          <StackPanel x:Name="Presets"/>
        </StackPanel>
        <StackPanel DockPanel.Dock="Bottom">
          <TextBlock x:Name="Summary" TextWrapping="Wrap" FontSize="15" Margin="0,0,0,6"/>
          <TextBlock x:Name="Diff" TextWrapping="Wrap" Foreground="#8B929E" FontSize="12.5" Margin="0,0,0,6"/>
          <TextBlock x:Name="Warn" TextWrapping="Wrap" Foreground="#FFB067" FontSize="13" Margin="0,0,0,12"/>
          <Button x:Name="Upd" Style="{StaticResource Card}" BorderBrush="#FF5A1F" Visibility="Collapsed" Margin="0,0,0,10"/>
          <Button x:Name="Fix" Style="{StaticResource Card}" BorderBrush="#FFB067" Visibility="Collapsed" Margin="0,0,0,10"/>
          <Button x:Name="Go" Style="{StaticResource Play}" Height="66" IsDefault="True"/>
          <TextBlock x:Name="Status" TextWrapping="Wrap" Foreground="#8B929E" FontSize="12" Margin="0,12,0,0"/>
          <TextBlock x:Name="Keys" TextWrapping="Wrap" Foreground="#5E6470" FontSize="11" Margin="0,6,0,0"/>
        </StackPanel>
        <Grid/>
      </DockPanel>
    </Border>
    <Grid Grid.Column="1">
      <Grid.RowDefinitions><RowDefinition Height="52"/><RowDefinition Height="Auto"/><RowDefinition Height="Auto"/><RowDefinition Height="*"/></Grid.RowDefinitions>
      <StackPanel Orientation="Horizontal" HorizontalAlignment="Right"><Button x:Name="Min" Style="{StaticResource Chrome}" Content="&#xE921;"/><Button x:Name="Close" Style="{StaticResource Chrome}" Content="&#xE8BB;" IsCancel="True"/></StackPanel>
      <StackPanel x:Name="Tabs" Grid.Row="1" Orientation="Horizontal" Margin="34,0,34,14"/>
      <TextBlock x:Name="Intro" Grid.Row="2" TextWrapping="Wrap" Foreground="#FFB067" FontSize="13" Margin="34,0,34,10" Visibility="Collapsed"/>
      <ScrollViewer x:Name="Scroll" Grid.Row="3" VerticalScrollBarVisibility="Auto"><StackPanel x:Name="Body" Margin="34,6,28,24"/></ScrollViewer>
    </Grid>
  </Grid></Border>
</Window>
'@
$win = [Windows.Markup.XamlReader]::Load((New-Object Xml.XmlNodeReader $xaml))
$ui = @{}
foreach ($n in 'PresetsTitle', 'Presets', 'Summary', 'Diff', 'Warn', 'Upd', 'Fix', 'Go', 'Status', 'Keys', 'Intro', 'Zoom', 'Min', 'Close', 'Tabs', 'Body', 'Scroll') { $ui[$n] = $win.FindName($n) }
# Size: the 1120×760 base is drawn at a zoom. Ctrl + and Ctrl − change it, Ctrl 0 brings the screen's own back; it is kept with the choices.
# A screen of 1440p or more at 100 % starts at 1.25 or 1.5: the window is a fixed size of device-independent pixels, so a 4K screen at 200 % needs nothing.
$wa = [Windows.SystemParameters]::WorkArea
$autoZoom = if ($wa.Height -ge 1600) { 1.5 } elseif ($wa.Height -ge 1250) { 1.25 } else { 1.0 }
function Fit {
    if ($Shot) { $ui.Zoom.ScaleX = 1; $ui.Zoom.ScaleY = 1; $win.Width = 1120; $win.Height = 760; return }   # a picture of the window is always the base size
    $z = [math]::Min($(if ($now._zoom) { $now._zoom } else { $autoZoom }), [math]::Min(($wa.Width - 24) / 960, ($wa.Height - 24) / 640))
    $ui.Zoom.ScaleX = $z; $ui.Zoom.ScaleY = $z
    $win.MinWidth = 960 * $z; $win.MinHeight = 640 * $z
    $win.Width = [math]::Min(1120 * $z, $wa.Width - 24); $win.Height = [math]::Min(760 * $z, $wa.Height - 24)
}
Fit
$brush = New-Object Windows.Media.BrushConverter
function Brush([string]$c) { $brush.ConvertFromString($c) }
$ui.PresetsTitle.Text = T 'Predefinições' 'Presets'
$script:tab = 0
$script:busy = $false
$rows = @{}

function Text([string]$s, [double]$size, [string]$colour) {
    $t = New-Object Windows.Controls.TextBlock
    $t.Text = $s; $t.FontSize = $size; $t.Foreground = Brush $colour; $t.TextWrapping = 'Wrap'
    $t
}
function Update {
    if (-not $rows.Count) { return }
    Settle
    $script:busy = $true
    $changed = 0
    foreach ($o in $options) {
        $r = $rows[$o.id]
        $r.box.Visibility = if ($o.tab -eq $script:tab) { 'Visible' } else { 'Collapsed' }
        $def = Def $o
        foreach ($b in $r.buttons) {
            $why = Why $o.id $b.Tag[1]
            $b.IsEnabled = -not $why
            $b.ToolTip = if ($why) { $why } else { $null }
            $b.IsChecked = $now[$o.id] -eq $b.Tag[1]
        }
        $v = @($o.values | Where-Object { $_[0] -eq $now[$o.id] })[0]
        $note = "$($v[2])"
        $r.note.Text = $note.TrimStart('!', '$')
        $r.note.Foreground = Brush $(if ($note.StartsWith('!')) { '#FFB067' } elseif ($note.StartsWith('$')) { '#E8A0A0' } else { '#8B929E' })
        $r.note.Visibility = if ($note) { 'Visible' } else { 'Collapsed' }
        # a choice off the default says so, beside the label, with what the default is
        if ($now[$o.id] -ne $def) {
            $changed++
            $dv = @($o.values | Where-Object { $_[0] -eq $def })[0]
            $r.chg.Text = (T 'alterado · padrão: ' 'changed · default: ') + $dv[1]
        } else { $r.chg.Text = '' }
    }
    $script:busy = $false
    if ($folderBox) {
        $folderBox.Visibility = if ($script:tab -eq 5) { 'Visible' } else { 'Collapsed' }
        $resetRow.Visibility = if ($script:tab -eq 5) { 'Collapsed' } else { 'Visible' }
        $resetBtn.IsEnabled = $changed -gt 0
        if ($script:tab -eq 5) { Refresh-Folders }
    }
    $i = 0
    foreach ($t in $ui.Tabs.Children) {
        $n = @($options | Where-Object { $_.tab -eq $i -and $now[$_.id] -ne (Def $_) }).Count
        $t.Content = $tabNames[$i] + $(if ($n) { " · $n" } else { '' })
        $i++
    }
    foreach ($b in $ui.Presets.Children) {
        $on = $true
        foreach ($k in $b.Tag.Keys) { if ($now[$k] -ne $b.Tag[$k]) { $on = $false } }
        $b.BorderBrush = Brush $(if ($on) { '#FF5A1F' } else { '#26282E' })
    }
    $name = { param($id) $o = @($options | Where-Object { $_.id -eq $id })[0]; @($o.values | Where-Object { $_[0] -eq $now[$id] })[0][1] }
    $dlss = if ($now.dlss -eq 'off') { 'FSR' } else { 'DLSS ' + (& $name 'dlss') }
    $fg = if ($now.fg -eq '0') { '' } else { ' · FG ' + $now.fg + '×' }
    $ui.Summary.Text = "$(& $name 'console') · $(& $name 'res')" + [Environment]::NewLine + "$dlss$fg · $(& $name 'cap') FPS · $(& $name 'screen')"
    $ui.Diff.Text = if ($changed) { (T "$changed escolha(s) fora do padrão. A predefinição Padrão volta tudo." "$changed choice(s) off the default. The Default preset brings them back.") } else { T 'Tudo no padrão do launcher (●).' 'Everything at the launcher default (●).' }
    $ui.Intro.Text = $tabIntro[$script:tab]
    $ui.Intro.Visibility = if ($tabIntro[$script:tab]) { 'Visible' } else { 'Collapsed' }
    $w = @()
    if ($now.console -eq 'series-x') { $w += (T 'O Series X é experimental nesta linha.' 'Series X is experimental on this line.') }
    if ($now.rt -ne '0') { $w += (T 'Ray tracing ainda não funciona direito.' 'Ray tracing does not work properly yet.') }
    if ($now.tudo) { $w += (T 'O conjunto não rodado está ligado: um defeito pode vir de qualquer item dele.' 'The not-yet-run set is on: a fault may come from any item in it.') }
    if (($now.console -eq 'series-x' -or $prebuilt) -and $now.dlss -ne 'off' -and -not $sdk) { $w += (T 'Os arquivos da NVIDIA (70 MB) serão baixados antes.' 'NVIDIA''s files (70 MB) will be fetched first.') }
    $ui.Warn.Text = $w -join ' '
    $ui.Warn.Visibility = if ($w) { 'Visible' } else { 'Collapsed' }
}
function Pick($id, $v) { $now[$id] = $v; Update }
function Save { if (-not $Shot) { $now | ConvertTo-Json | Set-Content $file -Encoding UTF8 } }

foreach ($p in $presets) {
    $b = New-Object Windows.Controls.Button
    $b.Style = $win.Resources['Card']; $b.Tag = $p.set
    $s = New-Object Windows.Controls.StackPanel
    [void]$s.Children.Add((Text $p.name 16 '#F4F3EF')); [void]$s.Children.Add((Text $p.note.TrimStart('!') 12 $(if ($p.note.StartsWith('!')) { '#FFB067' } else { '#8B929E' })))
    $b.Content = $s
    $b.Add_Click({ foreach ($k in $this.Tag.Keys) { $now[$k] = $this.Tag[$k] }; Update })
    [void]$ui.Presets.Children.Add($b)
}
$script:tab = $OpenTab
$i = 0
foreach ($t in $tabNames) {
    $b = New-Object Windows.Controls.RadioButton
    $b.Style = $win.Resources['Tab']; $b.Content = $t; $b.Tag = $i; $b.GroupName = 'tabs'; $b.IsChecked = $i -eq $OpenTab
    $b.ToolTip = "Ctrl+$($i + 1)"
    $b.Add_Checked({ $script:tab = $this.Tag; $ui.Scroll.ScrollToTop(); Update })
    [void]$ui.Tabs.Children.Add($b); $i++
}
# Restore defaults: every choice back to the launcher's default (the folders are not touched). Shown on the choice tabs.
$resetRow = New-Object Windows.Controls.StackPanel
$resetRow.HorizontalAlignment = 'Right'; $resetRow.Margin = '0,0,0,10'
$resetBtn = New-Object Windows.Controls.Button
$resetBtn.Style = $win.Resources['Act']; $resetBtn.Content = T 'Restaurar padrão' 'Restore defaults'
$resetBtn.ToolTip = T 'Volta todas as escolhas para o padrão do launcher. As pastas não mudam.' 'Puts every choice back to the launcher''s default. The folders do not change.'
$resetBtn.Add_Click({
    $r = [Windows.MessageBox]::Show((T 'Voltar todas as escolhas para o padrão? As pastas não mudam.' 'Put every choice back to the default? The folders do not change.'), "Butuca's Build", 'YesNo', 'Question')
    if ($r -eq 'Yes') { foreach ($o in $options) { $now[$o.id] = Def $o }; Update }
})
[void]$resetRow.Children.Add($resetBtn)
[void]$ui.Body.Children.Add($resetRow)
foreach ($o in $options) {
    $box = New-Object Windows.Controls.StackPanel
    $box.Margin = '0,0,0,18'
    if ($tips[$o.id]) { $box.ToolTip = $tips[$o.id] }
    $head = New-Object Windows.Controls.DockPanel
    $head.Margin = '0,0,0,8'
    $label = Text $o.label 15 '#F4F3EF'
    $chg = Text '' 12 '#FF9A6B'; $chg.VerticalAlignment = 'Bottom'; $chg.Margin = '14,0,0,1'
    foreach ($c in $label, $chg) { [void]$head.Children.Add($c) }
    $wrap = New-Object Windows.Controls.WrapPanel
    $note = Text '' 12.5 '#8B929E'
    $def = Def $o
    $buttons = foreach ($v in $o.values) {
        $b = New-Object Windows.Controls.RadioButton
        # the default carries a small dot, the same in every row
        $s = New-Object Windows.Controls.StackPanel; $s.Orientation = 'Horizontal'
        [void]$s.Children.Add((New-Object Windows.Controls.TextBlock -Property @{ Text = $v[1] }))
        if ($v[0] -eq $def) { [void]$s.Children.Add((New-Object Windows.Controls.TextBlock -Property @{ Text = ' ●'; FontSize = 8; Opacity = 0.55; VerticalAlignment = 'Center'; Margin = '2,1,0,0' })) }
        $b.Style = $win.Resources['Seg']; $b.Content = $s; $b.Tag = @($o.id, $v[0]); $b.GroupName = $o.id
        $b.Add_Checked({ if (-not $script:busy) { Pick $this.Tag[0] $this.Tag[1] } })
        [void]$wrap.Children.Add($b)
        $b
    }
    foreach ($c in $head, $wrap, $note) { [void]$box.Children.Add($c) }
    [void]$ui.Body.Children.Add($box)
    $rows[$o.id] = @{ box = $box; note = $note; chg = $chg; buttons = @($buttons) }
}

# --- the Pastas tab: each folder with what it is, where it points, whether it fits, and the buttons to change it.
function New-Act([string]$text, [string]$tip) {
    $b = New-Object Windows.Controls.Button
    $b.Style = $win.Resources['Act']; $b.Content = $text
    if ($tip) { $b.ToolTip = $tip }
    $b
}
$script:notice = $null
function Notice([string]$text) { $script:notice = @{ text = $text; until = (Get-Date).AddSeconds(25) }; State }
function Refresh-Folders {
    foreach ($f in $script:Folders) {
        $r = $frows[$f.key]
        $v = Folder-Value $f
        $c = Folder-Check $f $v
        $set = [bool](Local-Raw $f.key)
        $r.path.Text = if ($v) { $v + $(if (-not $set -and $f.kind -ne 'game') { T '   (padrão)' '   (default)' } else { '' }) } else { T '(não definida)' '(not set)' }
        $msg = $c.msg
        if ([Environment]::GetEnvironmentVariable($f.key)) { $msg += ' ' + (T 'Atenção: esta pasta está fixada por uma variável do Windows; trocar aqui só vale depois de apagá-la.' 'Note: this folder is fixed by a Windows variable; a change here only counts once it is removed.') }
        $r.status.Text = $msg
        $r.status.Foreground = Brush $(if ($c.ok) { '#7FD18B' } else { '#FFB067' })
        $r.open.IsEnabled = [bool]($v -and (Test-Path -LiteralPath $v -PathType Container))
        if ($r.reset) { $r.reset.IsEnabled = $set }
    }
}
function Change-Folder($f) {
    $cur = Folder-Value $f
    $p = Pick-Folder ($f.label + ': ' + $f.what) $cur
    if (-not $p) { return }
    $c = Folder-Check $f $p
    if (-not $c.ok) { [void][Windows.MessageBox]::Show($c.msg, $f.label, 'OK', 'Warning'); return }
    if (($f.kind -in 'data', 'cache') -and $cur -and $p -ne $cur -and (Test-Path -LiteralPath $cur -PathType Container)) {
        $ask = T 'O que já está na pasta antiga (saves incluídos) não é movido para a nova. Se quiser manter, copie a pasta antiga para a nova antes. Trocar mesmo assim?' 'What is in the old folder (saves included) is not moved to the new one. To keep it, copy the old folder to the new one first. Change anyway?'
        if ([Windows.MessageBox]::Show($ask, $f.label, 'YesNo', 'Warning') -ne 'Yes') { return }
    }
    Local-Set $f.key $p
    Refresh-Folders; State
}
function Open-Path([string]$path) { if ($path) { Start-Process explorer.exe -ArgumentList ('"' + $path + '"') } }
function Start-NvidiaDownload {
    $s = "$root\scripts\get-nvidia-sdks.ps1"
    [void](Start-Process powershell -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-Command', "& '$s'; Read-Host 'Enter'")
    Notice (T 'Baixando os arquivos da NVIDIA numa janela. Quando ela terminar, volte aqui.' 'Downloading NVIDIA''s files in a window. When it ends, come back here.')
}
function Copy-Diagnostic {
    $off = @($options | Where-Object { $now[$_.id] -ne (Def $_) } | ForEach-Object { "$($_.id)=$($now[$_.id])" })
    $extra = @('panel choices off default: ' + $(if ($off) { $off -join ', ' } else { 'none' }), ('panel language: ' + $(if ($pt) { 'pt' } else { 'en' })))
    [Windows.Clipboard]::SetText((Get-Diagnostic $extra))
    Notice (T 'Diagnóstico copiado. Cole na conversa com quem está ajudando.' 'Diagnostic copied. Paste it in the chat with whoever is helping.')
}

$folderBox = New-Object Windows.Controls.StackPanel
$folderBox.Visibility = 'Collapsed'
$frows = @{}
foreach ($f in $script:Folders) {
    $box = New-Object Windows.Controls.StackPanel
    $box.Margin = '0,0,0,22'
    $what = Text $f.what 12.5 '#8B929E'; $what.Margin = '0,2,0,6'
    $path = Text '' 13 '#C7CAD1'; $path.FontFamily = 'Consolas'; $path.Margin = '0,0,0,2'
    $st = Text '' 12.5 '#7FD18B'; $st.Margin = '0,0,0,8'
    $row = New-Object Windows.Controls.WrapPanel
    $change = New-Act (T 'Trocar...' 'Change...') (T 'Escolher outra pasta' 'Pick another folder'); $change.Tag = $f
    $open = New-Act (T 'Abrir pasta' 'Open folder') (T 'Abrir esta pasta no Explorer' 'Open this folder in Explorer'); $open.Tag = $f
    $change.Add_Click({ try { Change-Folder $this.Tag } catch { Notice "$_" } })
    $open.Add_Click({ try { Open-Path (Folder-Value $this.Tag) } catch { Notice "$_" } })
    [void]$row.Children.Add($change); [void]$row.Children.Add($open)
    $reset = $null
    if ($f.kind -ne 'game') {
        $reset = New-Act (T 'Voltar ao padrão' 'Back to default') (T 'Esquecer a escolha e usar o lugar padrão' 'Forget the choice and use the default place'); $reset.Tag = $f
        $reset.Add_Click({ Local-Clear $this.Tag.key; Refresh-Folders; State })
        [void]$row.Children.Add($reset)
    }
    foreach ($c in (Text $f.label 15 '#F4F3EF'), $what, $path, $st, $row) { [void]$box.Children.Add($c) }
    [void]$folderBox.Children.Add($box)
    $frows[$f.key] = @{ path = $path; status = $st; open = $open; reset = $reset }
}
$help = Text (T 'Ajuda' 'Help') 15 '#F4F3EF'; $help.Margin = '0,6,0,2'
$helpText = Text (T 'Se algo der errado, aperte Copiar diagnóstico e cole o texto na conversa com quem está ajudando (uma pessoa ou uma IA). O texto não leva o seu nome de usuário. Nunca envie arquivos do jogo nem a pasta do título.' 'If something goes wrong, press Copy diagnostic and paste the text in the chat with whoever is helping (a person or an AI). The text leaves out your user name. Never send game files or the title folder.') 12.5 '#8B929E'
$helpText.Margin = '0,2,0,8'
$helpRow = New-Object Windows.Controls.WrapPanel
$bDiag = New-Act (T 'Copiar diagnóstico' 'Copy diagnostic') (T 'Põe na área de transferência um texto curto com o que um ajudante precisa saber' 'Puts a short text on the clipboard with what a helper needs to know')
$bDiag.Add_Click({ try { Copy-Diagnostic } catch { Notice "$_" } })
$bHelp = New-Act (T 'Abrir AJUDA' 'Open HELP') (T 'O guia com os problemas mais comuns e onde fica cada ajuste (AJUDA.md)' 'The guide with the most common problems and where each setting lives (HELP.md)')
$bHelp.Add_Click({ $h = Join-Path $root $(if ($pt) { 'AJUDA.md' } else { 'HELP.md' }); if (Test-Path $h) { Start-Process notepad.exe -ArgumentList ('"' + $h + '"') } else { Notice (T 'AJUDA.md não está nesta pasta.' 'HELP.md is not in this folder.') } })
$bLogs = New-Act (T 'Abrir pasta dos logs' 'Open logs folder') (T 'Onde ficam as mensagens da última partida (last-run.log)' 'Where the last game''s messages are kept (last-run.log)')
$bLogs.Add_Click({ $d = Split-Path $script:RunLog; [void](New-Item -ItemType Directory -Force $d); Open-Path $d })
$bNv = New-Act (T 'Baixar arquivos da NVIDIA' 'Download NVIDIA files') (T 'Baixa da NVIDIA os arquivos do DLSS (uns 70 MB)' 'Downloads NVIDIA''s DLSS files (about 70 MB)')
$bNv.Add_Click({ try { Start-NvidiaDownload } catch { Notice "$_" } })
foreach ($c in $bDiag, $bHelp, $bLogs, $bNv) { [void]$helpRow.Children.Add($c) }
foreach ($c in $help, $helpText, $helpRow) { [void]$folderBox.Children.Add($c) }
[void]$ui.Body.Children.Add($folderBox)
Refresh-Folders

# --- the start
$runner = if ($env:VICTORY_RUNNER) { $env:VICTORY_RUNNER } else { "$root\target\release\victory.exe" }
$script:failed = $null
$script:rtx = [bool]($cards -match 'NVIDIA.*RTX')
$script:osOk = [Environment]::OSVersion.Version.Build -ge 22000
$script:oldDriver = $false
try {
    $g = Get-CimInstance Win32_VideoController | Where-Object { $_.Name -like 'NVIDIA*' } | Select-Object -First 1
    if ($g.DriverDate) { $script:oldDriver = ((Get-Date) - [datetime]$g.DriverDate).TotalDays -gt 400 }
} catch { }
# The first thing that stops the game or is worth saying, as @{ text; label; act; folders }, or $null. Only a missing exe or an unfit game or
# title folder stops the PLAY button; the rest is said and a button offers the fix.
function Get-Problem {
    if (-not (Test-Path $runner)) {
        return @{ text = $(if ($prebuilt) { T 'Faltam arquivos do programa (target\release\victory.exe). O antivírus pode tê-lo removido: descompacte o zip de novo.' 'Program files are missing (target\release\victory.exe). An antivirus may have removed it: unzip the package again.' } else { T 'Falta compilar: cargo build --release --locked -p victory' 'Not built: cargo build --release --locked -p victory' }) }
    }
    foreach ($f in $script:Folders) {
        if ($f.kind -notin 'game', 'title') { continue }
        $c = Folder-Check $f (Folder-Value $f)
        if (-not $c.ok) { return @{ folders = $true; text = $f.label + ': ' + $c.msg; label = (T 'Abrir a aba Pastas' 'Open the Folders tab'); act = { $ui.Tabs.Children[5].IsChecked = $true } } }
    }
    if (-not $script:osOk) { return @{ text = T 'Este programa precisa do Windows 11. Atualize o Windows.' 'This needs Windows 11. Update Windows.' } }
    if (-not $script:rtx) { return @{ text = T 'Não achei uma placa NVIDIA RTX. Este programa só roda em placa RTX; se você tem uma, instale o driver da NVIDIA.' 'No NVIDIA RTX card found. This only runs on an RTX card; if you have one, install NVIDIA''s driver.'; label = (T 'Abrir a página de drivers da NVIDIA' 'Open NVIDIA''s driver page'); act = { Start-Process 'https://www.nvidia.com/drivers' } } }
    if (-not $sdk -and ($now.console -eq 'series-x' -or $prebuilt) -and $now.dlss -ne 'off') { return @{ text = T 'Faltam os arquivos da NVIDIA para o DLSS (uns 70 MB). Eles são baixados ao jogar; dá para baixar agora.' 'NVIDIA''s DLSS files are missing (about 70 MB). They are fetched when you play; you can fetch them now.'; label = (T 'Baixar arquivos da NVIDIA agora' 'Download NVIDIA files now'); act = { Start-NvidiaDownload } } }
    if ($script:oldDriver) { return @{ text = T 'O driver da NVIDIA tem mais de um ano. Se der erro ou ficar lento, atualize.' 'The NVIDIA driver is over a year old. If you get errors or slowness, update it.'; label = (T 'Abrir a página de drivers da NVIDIA' 'Open NVIDIA''s driver page'); act = { Start-Process 'https://www.nvidia.com/drivers' } } }
    $null
}
$script:fixAct = $null
function Running { @(Get-Process victory -ErrorAction SilentlyContinue).Count -gt 0 }
$script:started = $null

# --- a newer version: the branch this clone follows is asked of its remote once, in a job beside the window (git ls-remote).
# Its head not in this checkout means a newer one; the button pulls it and builds again in a console of its own.
# Without git or a .git folder (a zip download) nothing is asked.
$AskNewer = { param($r)
    $ErrorActionPreference = 'Continue'
    $up = git -C $r rev-parse --abbrev-ref '@{upstream}' 2>$null
    if (-not $up) { return }
    $remote, $branch = "$up" -split '/', 2
    $sha = ("$(git -C $r ls-remote $remote "refs/heads/$branch" 2>$null)" -split '\s+')[0]
    if (-not $sha) { return }
    git -C $r merge-base --is-ancestor $sha HEAD 2>$null
    if ($LASTEXITCODE -ne 0) { $sha }
}
$script:ask = if (-not $Shot -and (Test-Path "$root\.git") -and (Get-Command git -ErrorAction SilentlyContinue)) { Start-Job -ScriptBlock $AskNewer -ArgumentList $root }
$script:newer = $null
$script:updating = $null
$ui.Upd.Content = T 'Nova versão disponível: atualizar e compilar' 'A newer version is out: update and build'
function Start-Update {
    $lines = @('@echo off', 'chcp 65001 >nul', 'title Butuca''s Build', ('cd /d "' + $root + '"'))
    $sdkDir = Local 'VICTORY_DLSS_SDK'
    if ($sdkDir) { $lines += 'set "VICTORY_DLSS_SDK=' + $sdkDir + '"' }
    $lines += 'git pull --ff-only || goto fail', 'cargo build --release --locked -p victory || goto fail'
    $lines += ('echo ' + (T 'Pronto: pode fechar esta janela.' 'Done: you may close this window.')), 'pause', 'exit /b 0'
    $lines += ':fail', ('echo ' + (T 'A atualização falhou: veja acima.' 'The update failed: see above.')), 'pause', 'exit /b 1'
    $cmd = Join-Path $home_ 'panel-update.cmd'
    [IO.File]::WriteAllText($cmd, (($lines -join [Environment]::NewLine) + [Environment]::NewLine), (New-Object Text.UTF8Encoding $false))
    $script:updating = Start-Process cmd.exe -ArgumentList '/c', ('"' + $cmd + '"') -WorkingDirectory $root -PassThru
    $script:newer = $null
    State
}
function State {
    if ($script:ask -and $script:ask.State -ne 'Running') {
        $script:newer = @(Receive-Job $script:ask -ErrorAction SilentlyContinue)[-1]
        Remove-Job $script:ask -Force
        $script:ask = $null
    }
    $updating = $script:updating -and -not $script:updating.HasExited
    $run = Running
    if ($script:started -and $script:started.HasExited -and -not $run) {
        $script:failed = if ($script:started.ExitCode) { $script:started.ExitCode } else { $null }
        $script:started = $null
        if ($win.WindowState -eq 'Minimized') { $win.WindowState = 'Normal'; [void]$win.Activate() }
    }
    $script:sdk = Find-Sdk
    $built = Test-Path $runner
    $pr = Get-Problem
    $script:fixAct = if ($pr) { $pr.act }
    $ui.Upd.Visibility = if ($script:newer -and -not $run -and -not $script:started) { 'Visible' } else { 'Collapsed' }
    $ui.Fix.Visibility = if ($pr -and $pr.label -and -not $run -and -not $script:started) { 'Visible' } else { 'Collapsed' }
    if ($pr -and $pr.label) { $ui.Fix.Content = $pr.label }
    $ui.Go.IsEnabled = $built -and -not $run -and -not $script:started -and -not $updating
    $ui.Go.Content = if ($run -or $script:started) { T 'JOGO ABERTO' 'RUNNING' } elseif ($pr -and $pr.folders) { T 'ACERTAR PASTAS' 'FIX FOLDERS' } else { T 'JOGAR' 'PLAY' }
    $amber = $true
    $ui.Status.Text = if ($script:notice -and (Get-Date) -lt $script:notice.until) { $script:notice.text }
        elseif ($pr) { $pr.text }
        elseif ($script:failed) { T "O jogo fechou (código $($script:failed)). Se ele caiu, abra a aba Pastas e aperte Copiar diagnóstico." "The game closed (code $($script:failed)). If it crashed, open the Folders tab and press Copy diagnostic." }
        else { $amber = $false; (T 'Versão de ' 'Built ') + (Get-Item $runner).LastWriteTime.ToString('g') }
    $ui.Status.Foreground = Brush $(if ($amber) { '#FFB067' } else { '#8B929E' })
}
function Start-Game {
    Save
    $pr = Get-Problem
    if ($pr -and $pr.folders) { $script:failed = $null; $ui.Tabs.Children[5].IsChecked = $true; State; return }
    $lines = @('@echo off', 'chcp 65001 >nul', 'title Butuca''s Build')
    if ($env:VICTORY_RUNNER) { $lines += 'set "VICTORY_RUNNER=' + $env:VICTORY_RUNNER + '"' }
    foreach ($kv in (Vars).GetEnumerator()) { $lines += 'set "' + $kv.Key + '=' + $kv.Value + '"' }
    if (($now.console -eq 'series-x' -or $prebuilt) -and $now.dlss -ne 'off' -and -not $sdk) {
        $lines += 'powershell -NoProfile -ExecutionPolicy Bypass -File "' + "$root\scripts\get-nvidia-sdks.ps1" + '"'
        $lines += 'set "VICTORY_STREAMLINE_DIR=' + "$root\nvidia-sdk\Streamline\bin\x64" + '"'
    }
    # The game's messages go to a file the player can send; the log window, when asked for, follows that file.
    [void](New-Item -ItemType Directory -Force (Split-Path $script:RunLog))
    $lines += 'set "VICTORY_LOG_FILE=' + $script:RunLog + '"'
    if ($now.log -ne '1') { $lines += 'set "VICTORY_LOG_WINDOW=0"' }
    $lines += 'call "' + "$root\Play-VIctory.cmd" + '"'
    $lines += 'exit /b %errorlevel%'
    $script:failed = $null
    $launch = Join-Path $home_ 'panel-launch.cmd'
    [IO.File]::WriteAllText($launch, (($lines -join [Environment]::NewLine) + [Environment]::NewLine), (New-Object Text.UTF8Encoding $false))
    $style = if ($now.log -eq '1') { 'Normal' } else { 'Minimized' }
    $script:started = Start-Process cmd.exe -ArgumentList '/c', ('"' + $launch + '"') -WorkingDirectory $root -WindowStyle $style -PassThru
    $win.WindowState = 'Minimized'
    State
}
$ui.Go.Add_Click({ try { Start-Game } catch { $ui.Status.Text = "$_" } })
$ui.Upd.Add_Click({ try { Start-Update } catch { $ui.Status.Text = "$_" } })
$ui.Fix.Add_Click({ try { if ($script:fixAct) { & $script:fixAct }; State } catch { $ui.Status.Text = "$_" } })
$ui.Min.Add_Click({ $win.WindowState = 'Minimized' })
$ui.Close.Add_Click({ $win.Close() })
$win.Add_Closing({ Save })
$ui.Keys.Text = T 'Ctrl+1…6 troca de aba · Ctrl + e − mudam o tamanho · Enter joga · Esc fecha · Ajuda: aba Pastas' 'Ctrl+1…6 switches tab · Ctrl + and − resize · Enter plays · Esc closes · Help: Folders tab'
$win.Add_PreviewKeyDown({ param($s, $e)
    if (-not ([Windows.Input.Keyboard]::Modifiers -band [Windows.Input.ModifierKeys]::Control)) { return }
    $k = "$($e.Key)"
    if ($k -match '^(D|NumPad)([1-6])$') { $ui.Tabs.Children[[int]$Matches[2] - 1].IsChecked = $true; $e.Handled = $true; return }
    $z = if ($now._zoom) { $now._zoom } else { $autoZoom }
    if ($k -in 'OemPlus', 'Add') { $now._zoom = [math]::Min(2.5, $z + 0.25) } elseif ($k -in 'OemMinus', 'Subtract') { $now._zoom = [math]::Max(1, $z - 0.25) } elseif ($k -in 'D0', 'NumPad0') { $now.Remove('_zoom') } else { return }
    Fit; $e.Handled = $true
})
$clock = New-Object Windows.Threading.DispatcherTimer
$clock.Interval = [TimeSpan]::FromSeconds(2)
$clock.Add_Tick({ State })
$clock.Start()
Update
State
if ($Shot) {
    # The window's own picture (not the screen): drawn off to the side, then rendered at -Scale times 96 dpi, the way a 200 % screen would.
    $win.ShowInTaskbar = $false; $win.WindowStartupLocation = 'Manual'; $win.Left = -30000; $win.Top = 0; $win.ShowActivated = $false
    $win.Add_ContentRendered({
        [void]$win.Dispatcher.BeginInvoke([Windows.Threading.DispatcherPriority]::ApplicationIdle, [Action]{
            $el = $win.Content
            $bmp = [Windows.Media.Imaging.RenderTargetBitmap]::new([int]($el.ActualWidth * $Scale), [int]($el.ActualHeight * $Scale), 96 * $Scale, 96 * $Scale, [Windows.Media.PixelFormats]::Pbgra32)
            $bmp.Render($el)
            $enc = New-Object Windows.Media.Imaging.PngBitmapEncoder
            $enc.Frames.Add([Windows.Media.Imaging.BitmapFrame]::Create($bmp))
            $fs = [IO.File]::Create($Shot); $enc.Save($fs); $fs.Close()
            $win.Close()
        })
    })
}
[void]$win.ShowDialog()
