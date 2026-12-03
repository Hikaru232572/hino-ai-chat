Unicode true
Name "Hino S7 isolated uninstall hook fixture"
OutFile "${FIXTURE_DIR}\fixture.exe"
SilentInstall silent
SilentUnInstall silent
RequestExecutionLevel user
!include LogicLib.nsh
!include FileFunc.nsh
!define BUNDLEID "chat.hino.desktop"
!define MANUKEY "Software\HinoS7HookFixture"
!define MANUPRODUCTKEY "${MANUKEY}\SyntheticApp"
Var UpdateMode
Var DeleteAppDataCheckboxState
!include "..\src-tauri\windows\installer-hooks.nsh"

Section
  WriteUninstaller "$EXEDIR\uninstall-fixture.exe"
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  StrCpy $DeleteAppDataCheckboxState 1
  StrCpy $UpdateMode 0
  ${GetParameters} $0
  ${GetOptions} $0 "/UPDATE" $1
  ${IfNot} ${Errors}
    StrCpy $UpdateMode 1
  ${EndIf}
  !insertmacro NSIS_HOOK_PREUNINSTALL
  !insertmacro NSIS_HOOK_POSTUNINSTALL
SectionEnd
