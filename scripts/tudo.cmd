@echo off
rem The set of what was compiled on 28/11 and not yet run in the game, on together (VICTORY_TUDO=1: Play-VIctory.cmd calls this
rem before its own defaults, so what is set here wins over them and what the shell set wins over both). Nothing here is a
rem default: with VICTORY_TUDO unset this file is not read.
rem Groups, to halve a fault: VICTORY_TUDO_FREEZE=0, VICTORY_TUDO_FRAME=0, VICTORY_TUDO_LUZ=0, VICTORY_TUDO_SHADER=0 leave one out;
rem one switch alone is left out by setting it to 0 in the shell. VICTORY_TUDO_COMPUTE=1 adds the compute pipelines from pieces,
rem which made the world grey before (cp0, cp1): with it on nothing else can be judged by the picture. VICTORY_TUDO_WAVE=1 adds the
rem last-resort lowering of the 20 wave64 compute programs with none: a form that lost the card before in other programs.
if not "%VICTORY_TUDO_FREEZE%"=="0" call :freeze
if not "%VICTORY_TUDO_FRAME%"=="0" call :frame
if not "%VICTORY_TUDO_LUZ%"=="0" call :luz
if not "%VICTORY_TUDO_SHADER%"=="0" call :shader
if "%VICTORY_TUDO_COMPUTE%"=="1" call :compute
if "%VICTORY_TUDO_WAVE%"=="1" if not defined VICTORY_WAVE_WIDE_LAST set "VICTORY_WAVE_WIDE_LAST=1"
exit /b 0

:freeze
rem The first world send: its memory made while the title loads, its pages copied in pieces (send.rs, pretake).
if not defined VICTORY_FIRST_SEND_AHEAD set "VICTORY_FIRST_SEND_AHEAD=1"
if not defined VICTORY_PRETAKE_PIECES set "VICTORY_PRETAKE_PIECES=1"
rem New memory: the wait is kept only where a slot could show it to lists in flight (host/resident.rs). The launcher's 0 has no wait at all.
if not defined VICTORY_WAIT_RESIDENT set "VICTORY_WAIT_RESIDENT=2"
rem Page mapping against the landing: texels held back while a mapping changes; mappings that change nothing skipped.
if not defined VICTORY_REMAP_LAND_LATER set "VICTORY_REMAP_LAND_LATER=1"
if not defined VICTORY_MAP_SAME set "VICTORY_MAP_SAME=1"
rem Dynamic descriptor slots: a bigger ring on a capped view heap, and a wait for it in place of a refused slot.
if not defined VICTORY_DYNAMIC_SLOTS set "VICTORY_DYNAMIC_SLOTS=524288"
if not defined VICTORY_DYNAMIC_WAIT set "VICTORY_DYNAMIC_WAIT=1"
exit /b 0

:frame
rem Our own card passes: the runs of one copy in one dispatch; two ambient passes in one stretch.
if not defined VICTORY_CARD_PASS_JOIN set "VICTORY_CARD_PASS_JOIN=1"
if not defined VICTORY_AMBIENT_OVERLAP set "VICTORY_AMBIENT_OVERLAP=1"
if not defined VICTORY_EARLY_DEPTH set "VICTORY_EARLY_DEPTH=1"
exit /b 0

:luz
rem Interiors (docs/interior-light.md): reflections and glass held to the room's light, and a floor for surfaces far from any lit one.
if not defined VICTORY_AMBIENT_SPECULAR set "VICTORY_AMBIENT_SPECULAR=1"
if not defined VICTORY_AMBIENT_SPECULAR_NODEPTH set "VICTORY_AMBIENT_SPECULAR_NODEPTH=1"
if not defined VICTORY_AMBIENT_SPECULAR_ALPHA set "VICTORY_AMBIENT_SPECULAR_ALPHA=2"
if not defined VICTORY_AMBIENT_ONCE set "VICTORY_AMBIENT_ONCE=1"
if not defined VICTORY_AMBIENT_ROOM set "VICTORY_AMBIENT_ROOM=0.35"
exit /b 0

:shader
rem Console formats, translation gaps and texture changes of the error ledger.
if not defined VICTORY_CONSOLE_FORMATS set "VICTORY_CONSOLE_FORMATS=1"
if not defined VICTORY_SHADER_RAW_GRAPHICS set "VICTORY_SHADER_RAW_GRAPHICS=1"
if not defined VICTORY_PIECES_HEAP_PAIR set "VICTORY_PIECES_HEAP_PAIR=1"
if not defined VICTORY_SHADER_BFM64 set "VICTORY_SHADER_BFM64=1"
rem Only programs that did not translate change: masks from a select of constants, an input read in two modes, more fetch formats.
if not defined VICTORY_SHADER_MASK_SELECT set "VICTORY_SHADER_MASK_SELECT=1"
if not defined VICTORY_SHADER_PS_MIXED_INTERP set "VICTORY_SHADER_PS_MIXED_INTERP=1"
if not defined VICTORY_SHADER_FETCH_FORMATS set "VICTORY_SHADER_FETCH_FORMATS=1"
if not defined VICTORY_PIECES_FP16_HALF set "VICTORY_PIECES_FP16_HALF=1"
if not defined VICTORY_TEX_TOLD set "VICTORY_TEX_TOLD=1"
exit /b 0

:compute
if not defined VICTORY_PIPELINE_PIECES_ONLY set "VICTORY_PIPELINE_PIECES_ONLY=all"
if not defined VICTORY_PIECES_COMPUTE_FIX set "VICTORY_PIECES_COMPUTE_FIX=1"
if not defined VICTORY_PIECES_IDENTITY set "VICTORY_PIECES_IDENTITY=1"
exit /b 0
