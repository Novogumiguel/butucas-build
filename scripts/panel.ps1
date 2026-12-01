# The launcher's panel (Launcher.cmd): pick the console, picture, upscaling, frame generation, card and input, press play.
# It only sets VICTORY_... variables and starts Play-VIctory.cmd, whose defaults stand for everything not shown here.
# Choices are kept in %LOCALAPPDATA%\victory\panel.json; each start's variables are written to panel-launch.cmd beside it.
#   panel.ps1 -Print    writes the variables of the saved choices and stops
param([switch]$Print)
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
$hags = (Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\GraphicsDrivers' -ErrorAction SilentlyContinue).HwSchMode -eq 2
$sdk = @((Join-Path $root 'nvidia-sdk\Streamline\bin\x64'), (Join-Path $home_ 'nvidia-sdk\Streamline\bin\x64')) |
    Where-Object { Test-Path (Join-Path $_ 'sl.dlss.dll') } | Select-Object -First 1
function Local([string]$name) {
    $v = [Environment]::GetEnvironmentVariable($name)
    if (-not $v -and (Test-Path "$root\local.cmd")) {
        $m = [regex]::Match([IO.File]::ReadAllText("$root\local.cmd"), '(?im)set\s+"' + $name + '=([^"]*)"')
        if ($m.Success) { $v = $m.Groups[1].Value }
    }
    $v
}

# --- the choices: id, group, label, then value | name | what is known of it ('!' first: not proven here). The first is the default, unless 'first' names another.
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
        @('quality', 'Quality', (T '67% da resolução por eixo: mais nítido, mais placa.' '67% of the size per axis: sharper, more of the card.')),
        @('dlaa', 'DLAA', (T 'Resolução cheia: o mais nítido e o mais pesado.' 'Full size: the sharpest and the heaviest.')),
        @('ultra', 'Ultra Perf', (T 'Um terço da resolução: o mais leve e o mais borrado.' 'A third of the size: the lightest and softest.')),
        @('off', (T 'Desligado' 'Off'), (T 'O FSR do próprio jogo, cerca de 7 ms por quadro mais lento.' 'The title''s own FSR, some 7 ms a frame slower.'))) }
    @{ id = 'model'; tab = 0; label = (T 'Modelo do DLSS' 'DLSS model'); values = @(
        @('', (T 'Padrão' 'Default'), (T 'O que a NVIDIA escolhe para o modo.' 'What NVIDIA picks for the mode.')),
        @('k', 'K', (T 'Transformer.' 'Transformer.')), @('j', 'J', (T 'Transformer, mais estável e mais suave.' 'Transformer, steadier and softer.')),
        @('m', 'M', (T 'Segunda geração do Transformer.' 'Second generation transformer.')), @('l', 'L', (T 'Segunda geração, para Ultra Performance.' 'Second generation, for Ultra Performance.'))) }
    @{ id = 'fg'; tab = 0; label = (T 'Geração de quadros' 'Frame generation'); values = @(
        @('0', (T 'Desligada' 'Off'), (T 'Só quadros de verdade.' 'Rendered frames only.')),
        @('2', '2×', (T 'Dobra os quadros mostrados com o jogo em foco; a resposta do controle não melhora.' 'Shows twice the frames while the game has the focus; the response does not improve.')),
        @('3', '3×', (T '!Precisa de RTX 50.' '!Needs an RTX 50.')), @('4', '4×', (T '!Precisa de RTX 50.' '!Needs an RTX 50.'))) }
    @{ id = 'cap'; tab = 0; label = (T 'Limite de FPS' 'Frame rate cap'); values = @(
        @('16.667', '60', (T 'O ritmo medido.' 'The measured pace.')), @('33.333', '30', (T 'O ritmo do jogo no console.' 'The title''s own pace.')),
        @('8.333', '120', (T '!Sem ganho em cena pesada.' '!No gain in a heavy scene.'))) }
    @{ id = 'screen'; tab = 1; label = (T 'Janela' 'Window'); values = @(
        @('1', 'Borderless', (T 'Sem borda, do tamanho do monitor principal.' 'No border, the size of the main monitor.')),
        @('0', (T 'Janela' 'Windowed'), (T 'Janela normal.' 'A plain window.'))) }
    @{ id = 'aspect'; tab = 1; label = (T 'Proporção' 'Shape'); values = @(
        @('1', (T 'Manter' 'Keep'), (T 'Imagem sem distorção; barras pretas se o monitor for mais largo.' 'No distortion; black bars where the screen is wider.')),
        @('0', (T 'Esticar' 'Stretch'), (T 'Enche a tela e distorce em monitor ultrawide.' 'Fills the screen and distorts on an ultrawide.'))) }
    @{ id = 'card'; tab = 1; label = (T 'Placa de vídeo' 'Graphics card'); values = @(
        , @('', (T 'Automática' 'Automatic'), (T 'A primeira que o Windows lista.' 'The first one Windows lists.'))) + @($cards | ForEach-Object {
            , @($_, ($_ -replace 'NVIDIA GeForce |\(TM\)|AMD Radeon RX ', ''), $_) }) }
    @{ id = 'hdr'; tab = 1; label = 'HDR10'; values = @(
        @('', (T 'Desligado' 'Off'), 'SDR.'), @('1', (T 'Ligado' 'On'), (T '!O HDR do Windows precisa estar ligado.' '!Windows HDR has to be on.'))) }
    @{ id = 'rt'; tab = 1; label = 'Ray tracing'; values = @(
        @('0', (T 'Desligado' 'Off'), (T 'Uma estimativa faz a luz indireta.' 'An estimate stands in for the indirect light.')),
        @('1', (T 'Do jogo' 'The title''s'), (T '!Lento, e interiores saem escuros.' '!Slow, and interiors come out dark.')),
        @('native', (T 'Nativo' 'Native'), (T '!Nunca testado de ponta a ponta: pode fechar o jogo.' '!Never run end to end: may end the game.'))) }
    @{ id = 'light'; tab = 1; label = (T 'Luz indireta estimada' 'Light estimate'); values = @(
        @('1.5', (T 'Forte' 'Strong'), (T 'Perto do console em interiores.' 'Near the console indoors.')),
        @('1', (T 'Média' 'Medium'), (T 'Mais contraste.' 'More contrast.')), @('0.8', (T 'Fraca' 'Weak'), (T 'Interiores bem escuros.' 'Very dark indoors.'))) }
    @{ id = 'lod'; tab = 1; label = (T 'Detalhe ao longe' 'Far detail'); values = @(
        @('0.5', (T 'Metade' 'Half'), (T 'Corta geometria distante: cerca de 3 ms a menos por quadro.' 'Cuts far geometry: some 3 ms a frame less.')),
        @('0.75', '75%', (T 'Entre os dois.' 'In between.')), @('1', (T 'Cheio' 'Full'), (T 'A distância do próprio jogo.' 'The title''s own distance.'))) }
    @{ id = 'prompts'; tab = 2; label = (T 'Botões na tela' 'Button prompts'); values = @(
        @('auto', (T 'Automático' 'Automatic'), (T 'Segue o último controle usado.' 'Follows the device last used.')),
        @('xbox', 'Xbox', 'A B X Y'), @('ps', 'PlayStation', '✕ ○ □ △'), @('keys', (T 'Teclado' 'Keyboard'), (T 'Teclas.' 'Keys.'))) }
    @{ id = 'mouse'; tab = 2; label = (T 'Mouse na câmera' 'Mouse look'); values = @(
        @('1', (T 'Ligado' 'On'), (T 'O mouse vira a câmera; Alt solta o cursor.' 'The mouse turns the camera; Alt frees the cursor.')), @('0', (T 'Desligado' 'Off'), (T 'Mouse livre.' 'The mouse is free.'))) }
    @{ id = 'sens'; tab = 2; first = '3'; label = (T 'Sensibilidade' 'Sensitivity'); values = @(
        @('1', '1', (T 'Lenta.' 'Slow.')), @('2', '2', ''), @('3', '3', (T 'O padrão.' 'The default.')), @('4', '4', ''), @('5', '5', (T 'Rápida.' 'Fast.'))) }
    @{ id = 'inverty'; tab = 2; label = (T 'Inverter eixo Y' 'Invert Y'); values = @(@('', (T 'Não' 'No'), ''), @('1', (T 'Sim' 'Yes'), '')) }
    @{ id = 'fps'; tab = 1; label = (T 'Contador de FPS' 'FPS counter'); values = @(
        @('2', (T 'Translúcido' 'Clear'), (T 'Só o número, no canto superior direito.' 'Only the number, in the top right corner.')),
        @('1', (T 'Caixa' 'Box'), (T 'Caixa preta à esquerda, com o que está carregando.' 'A black box at the left, with what is loading.')),
        @('0', (T 'Desligado' 'Off'), (T 'F3 ainda abre o painel completo.' 'F3 still opens the full panel.'))) }
    @{ id = 'log'; tab = 2; label = (T 'Janela de log' 'Log window'); values = @(
        @('1', (T 'Mostrar' 'Show'), (T 'Terminal com cores: FPS e avisos ao vivo.' 'A coloured terminal: frame rate and warnings.')), @('0', (T 'Minimizada' 'Minimised'), (T 'O terminal abre minimizado.' 'The terminal opens minimised.'))) }
)
$presets = @(
    @{ name = (T 'Fluido' 'Smooth'); note = (T 'O mais rápido sem geração de quadros' 'The fastest without frame generation'); set = @{ console = 'series-s'; res = '1080'; dlss = 'performance'; model = ''; fg = '0'; cap = '16.667'; rt = '0'; lod = '0.5'; light = '1.5' } }
    @{ name = (T 'Fluido + 2×' 'Smooth + 2×'); note = (T 'O mesmo, com geração de quadros' 'The same, with frame generation'); set = @{ console = 'series-s'; res = '1080'; dlss = 'performance'; model = ''; fg = '2'; cap = '16.667'; rt = '0'; lod = '0.5'; light = '1.5' } }
    @{ name = (T 'Nítido' 'Sharp'); note = (T 'DLSS Quality e detalhe cheio' 'DLSS Quality and full detail'); set = @{ console = 'series-s'; res = '1080'; dlss = 'quality'; model = ''; fg = '0'; cap = '16.667'; rt = '0'; lod = '1'; light = '1.5' } }
    @{ name = 'Ultrawide'; note = (T 'Series X, 21:9 de verdade: cerca de 21 fps' 'Series X, a true 21:9: some 21 fps'); set = @{ console = 'series-x'; res = '3440x1440'; dlss = 'performance'; model = ''; fg = '0'; cap = '16.667'; rt = '0'; lod = '0.5'; light = '1.5' } }
)

$now = @{}
foreach ($o in $options) { $now[$o.id] = if ($o.first) { $o.first } else { $o.values[0][0] } }
if (Test-Path $file) {
    try {
        $saved = Get-Content $file -Raw -Encoding UTF8 | ConvertFrom-Json
        foreach ($o in $options) { $v = $saved.($o.id); if ($null -ne $v -and @($o.values | ForEach-Object { $_[0] }) -contains "$v") { $now[$o.id] = "$v" } }
    } catch { }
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
    } elseif ($now.dlss -ne 'off') {
        $e.VICTORY_DLSS = 'ngx'; $e.VICTORY_DLSS_MODE = $now.dlss
        if ($now.fg -ne '0') { $e.VICTORY_FRAME_GEN = '1'; $e.VICTORY_FRAME_GEN_FRAMES = "$([int]$now.fg - 1)" }
    }
    if ($now.dlss -eq 'off') { $e.VICTORY_DLSS = '0' }
    $e
}
Settle
if ($Print) { (Vars).GetEnumerator() | ForEach-Object { "$($_.Key)=$($_.Value)" }; return }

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
      <Setter Property="Foreground" Value="#8B929E"/><Setter Property="FontSize" Value="16"/><Setter Property="Cursor" Value="Hand"/><Setter Property="Margin" Value="0,0,28,0"/>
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
    <Style TargetType="ToolTip"><Setter Property="Background" Value="#1C1411"/><Setter Property="Foreground" Value="#F4F3EF"/><Setter Property="BorderBrush" Value="#FF5A1F"/></Style>
    <Style TargetType="ScrollBar"><Setter Property="Width" Value="6"/><Setter Property="Background" Value="Transparent"/>
      <Setter Property="Template"><Setter.Value><ControlTemplate TargetType="ScrollBar"><Track x:Name="PART_Track" IsDirectionReversed="True"><Track.Thumb><Thumb><Thumb.Template><ControlTemplate TargetType="Thumb"><Border Background="#2C2F36" CornerRadius="3"/></ControlTemplate></Thumb.Template></Thumb></Track.Thumb></Track></ControlTemplate></Setter.Value></Setter></Style>
  </Window.Resources>
  <Border BorderBrush="#26282E" BorderThickness="1" Background="#09090B">
  <Grid>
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
          <TextBlock x:Name="Warn" TextWrapping="Wrap" Foreground="#FFB067" FontSize="13" Margin="0,0,0,12"/>
          <Button x:Name="Go" Style="{StaticResource Play}" Height="66" IsDefault="True"/>
          <TextBlock x:Name="Status" TextWrapping="Wrap" Foreground="#8B929E" FontSize="12" Margin="0,12,0,0"/>
        </StackPanel>
        <Grid/>
      </DockPanel>
    </Border>
    <Grid Grid.Column="1">
      <Grid.RowDefinitions><RowDefinition Height="52"/><RowDefinition Height="Auto"/><RowDefinition Height="*"/></Grid.RowDefinitions>
      <StackPanel Orientation="Horizontal" HorizontalAlignment="Right"><Button x:Name="Min" Style="{StaticResource Chrome}" Content="&#xE921;"/><Button x:Name="Close" Style="{StaticResource Chrome}" Content="&#xE8BB;" IsCancel="True"/></StackPanel>
      <StackPanel x:Name="Tabs" Grid.Row="1" Orientation="Horizontal" Margin="34,0,34,14"/>
      <ScrollViewer x:Name="Scroll" Grid.Row="2" VerticalScrollBarVisibility="Auto"><StackPanel x:Name="Body" Margin="34,6,28,24"/></ScrollViewer>
    </Grid>
  </Grid></Border>
</Window>
'@
$win = [Windows.Markup.XamlReader]::Load((New-Object Xml.XmlNodeReader $xaml))
$ui = @{}
foreach ($n in 'PresetsTitle', 'Presets', 'Summary', 'Warn', 'Go', 'Status', 'Min', 'Close', 'Tabs', 'Body', 'Scroll') { $ui[$n] = $win.FindName($n) }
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
    Settle
    $script:busy = $true
    foreach ($o in $options) {
        $r = $rows[$o.id]
        $r.box.Visibility = if ($o.tab -eq $script:tab) { 'Visible' } else { 'Collapsed' }
        foreach ($b in $r.buttons) {
            $why = Why $o.id $b.Tag[1]
            $b.IsEnabled = -not $why
            $b.ToolTip = if ($why) { $why } else { $null }
            $b.IsChecked = $now[$o.id] -eq $b.Tag[1]
        }
        $v = @($o.values | Where-Object { $_[0] -eq $now[$o.id] })[0]
        $note = "$($v[2])"
        $r.note.Text = $note.TrimStart('!')
        $r.note.Foreground = Brush $(if ($note.StartsWith('!')) { '#FFB067' } else { '#8B929E' })
        $r.note.Visibility = if ($note) { 'Visible' } else { 'Collapsed' }
    }
    $script:busy = $false
    foreach ($b in $ui.Presets.Children) {
        $on = $true
        foreach ($k in $b.Tag.Keys) { if ($now[$k] -ne $b.Tag[$k]) { $on = $false } }
        $b.BorderBrush = Brush $(if ($on) { '#FF5A1F' } else { '#26282E' })
    }
    $name = { param($id) $o = @($options | Where-Object { $_.id -eq $id })[0]; @($o.values | Where-Object { $_[0] -eq $now[$id] })[0][1] }
    $dlss = if ($now.dlss -eq 'off') { 'FSR' } else { 'DLSS ' + (& $name 'dlss') }
    $fg = if ($now.fg -eq '0') { '' } else { ' · FG ' + $now.fg + '×' }
    $ui.Summary.Text = "$(& $name 'console') · $(& $name 'res')" + [Environment]::NewLine + "$dlss$fg · $(& $name 'cap') FPS · $(& $name 'screen')"
    $w = @()
    if ($now.console -eq 'series-x') { $w += (T 'O Series X é experimental nesta linha.' 'Series X is experimental on this line.') }
    if ($now.rt -ne '0') { $w += (T 'Ray tracing ainda não funciona direito.' 'Ray tracing does not work properly yet.') }
    if ($now.console -eq 'series-x' -and $now.dlss -ne 'off' -and -not $sdk) { $w += (T 'Os arquivos da NVIDIA (70 MB) serão baixados antes.' 'NVIDIA''s files (70 MB) will be fetched first.') }
    $ui.Warn.Text = $w -join ' '
    $ui.Warn.Visibility = if ($w) { 'Visible' } else { 'Collapsed' }
}
function Pick($id, $v) { $now[$id] = $v; Update }
function Save { $now | ConvertTo-Json | Set-Content $file -Encoding UTF8 }

foreach ($p in $presets) {
    $b = New-Object Windows.Controls.Button
    $b.Style = $win.Resources['Card']; $b.Tag = $p.set
    $s = New-Object Windows.Controls.StackPanel
    [void]$s.Children.Add((Text $p.name 16 '#F4F3EF')); [void]$s.Children.Add((Text $p.note 12 '#8B929E'))
    $b.Content = $s
    $b.Add_Click({ foreach ($k in $this.Tag.Keys) { $now[$k] = $this.Tag[$k] }; Update })
    [void]$ui.Presets.Children.Add($b)
}
$i = 0
foreach ($t in (T 'Imagem' 'Picture'), (T 'Tela e luz' 'Screen and light'), (T 'Controles' 'Controls')) {
    $b = New-Object Windows.Controls.RadioButton
    $b.Style = $win.Resources['Tab']; $b.Content = $t; $b.Tag = $i; $b.GroupName = 'tabs'; $b.IsChecked = $i -eq 0
    $b.Add_Checked({ $script:tab = $this.Tag; $ui.Scroll.ScrollToTop(); Update })
    [void]$ui.Tabs.Children.Add($b); $i++
}
foreach ($o in $options) {
    $box = New-Object Windows.Controls.StackPanel
    $box.Margin = '0,0,0,18'
    $label = Text $o.label 15 '#F4F3EF'; $label.Margin = '0,0,0,8'
    $wrap = New-Object Windows.Controls.WrapPanel
    $note = Text '' 12.5 '#8B929E'
    $buttons = foreach ($v in $o.values) {
        $b = New-Object Windows.Controls.RadioButton
        $b.Style = $win.Resources['Seg']; $b.Content = $v[1]; $b.Tag = @($o.id, $v[0]); $b.GroupName = $o.id
        $b.Add_Checked({ if (-not $script:busy) { Pick $this.Tag[0] $this.Tag[1] } })
        [void]$wrap.Children.Add($b)
        $b
    }
    foreach ($c in $label, $wrap, $note) { [void]$box.Children.Add($c) }
    [void]$ui.Body.Children.Add($box)
    $rows[$o.id] = @{ box = $box; note = $note; buttons = @($buttons) }
}

# --- the start
$script:game = Local 'VICTORY_GAME_DIR'
$runner = if ($env:VICTORY_RUNNER) { $env:VICTORY_RUNNER } else { "$root\target\release\victory.exe" }
function GameThere { $script:game -and ((Test-Path "$script:game\game_scarlett_master.exe") -or (Test-Path "$script:game\gta6.exe")) }
function Running { @(Get-Process victory -ErrorAction SilentlyContinue).Count -gt 0 }
$script:started = $null
function State {
    $run = Running
    if ($script:started -and $script:started.HasExited -and -not $run) {
        $script:started = $null
        if ($win.WindowState -eq 'Minimized') { $win.WindowState = 'Normal'; [void]$win.Activate() }
    }
    $there = GameThere
    $built = Test-Path $runner
    $ui.Go.IsEnabled = $built -and -not $run -and -not $script:started
    $ui.Go.Content = if ($run -or $script:started) { T 'JOGO ABERTO' 'RUNNING' } elseif (-not $there) { T 'ESCOLHER PASTA' 'CHOOSE FOLDER' } else { T 'JOGAR' 'PLAY' }
    $ui.Status.Text = if (-not $built) { T 'Falta compilar: cargo build --release --locked -p victory' 'Not built: cargo build --release --locked -p victory' }
        elseif (-not $there) { T 'Aponte a pasta da sua cópia do jogo.' 'Point at the folder of your own copy.' }
        else { (T 'Versão de ' 'Built ') + (Get-Item $runner).LastWriteTime.ToString('g') }
}
function Start-Game {
    Save
    if (-not (GameThere)) {
        $d = New-Object Windows.Forms.FolderBrowserDialog
        if ($d.ShowDialog() -eq 'OK') {
            $script:game = $d.SelectedPath
            if (GameThere) { Add-Content "$root\local.cmd" ('@if not defined VICTORY_GAME_DIR set "VICTORY_GAME_DIR=' + $script:game + '"') } else { $script:game = $null }
        }
        State
        return
    }
    $lines = @('@echo off', 'chcp 65001 >nul', 'title Butuca''s Build')
    if ($env:VICTORY_RUNNER) { $lines += 'set "VICTORY_RUNNER=' + $env:VICTORY_RUNNER + '"' }
    foreach ($kv in (Vars).GetEnumerator()) { $lines += 'set "' + $kv.Key + '=' + $kv.Value + '"' }
    if ($now.console -eq 'series-x' -and $now.dlss -ne 'off' -and -not $sdk) {
        $lines += 'powershell -NoProfile -ExecutionPolicy Bypass -File "' + "$root\scripts\get-nvidia-sdks.ps1" + '"'
        $lines += 'set "VICTORY_STREAMLINE_DIR=' + "$root\nvidia-sdk\Streamline\bin\x64" + '"'
    }
    $lines += 'call "' + "$root\Play-VIctory.cmd" + '"'
    $lines += 'if errorlevel 1 pause'
    $launch = Join-Path $home_ 'panel-launch.cmd'
    [IO.File]::WriteAllText($launch, (($lines -join [Environment]::NewLine) + [Environment]::NewLine), (New-Object Text.UTF8Encoding $false))
    $style = if ($now.log -eq '1') { 'Normal' } else { 'Minimized' }
    $script:started = Start-Process cmd.exe -ArgumentList '/c', ('"' + $launch + '"') -WorkingDirectory $root -WindowStyle $style -PassThru
    $win.WindowState = 'Minimized'
    State
}
$ui.Go.Add_Click({ try { Start-Game } catch { $ui.Status.Text = "$_" } })
$ui.Min.Add_Click({ $win.WindowState = 'Minimized' })
$ui.Close.Add_Click({ $win.Close() })
$win.Add_Closing({ Save })
$clock = New-Object Windows.Threading.DispatcherTimer
$clock.Interval = [TimeSpan]::FromSeconds(2)
$clock.Add_Tick({ State })
$clock.Start()
Update
State
[void]$win.ShowDialog()
