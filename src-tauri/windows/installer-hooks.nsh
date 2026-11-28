; Match lib.rs's LOCALAPPDATA/hino-ai-chat storage. Respect process-local
; AppData roots so an isolated acceptance uninstall cannot touch normal data.
Var HinoDeleteAppData
Var HinoLocalDataRoot
Var HinoRoamingDataRoot

!macro NSIS_HOOK_PREUNINSTALL
  StrCpy $HinoDeleteAppData 0
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    ReadEnvStr $HinoLocalDataRoot LOCALAPPDATA
    ${If} $HinoLocalDataRoot == ""
      StrCpy $HinoLocalDataRoot "$LOCALAPPDATA"
    ${EndIf}
    ReadEnvStr $HinoRoamingDataRoot APPDATA
    ${If} $HinoRoamingDataRoot == ""
      StrCpy $HinoRoamingDataRoot "$APPDATA"
    ${EndIf}
    ClearErrors
    GetFullPathName $HinoLocalDataRoot "$HinoLocalDataRoot"
    IfErrors hino_invalid_data_path
    StrCmp $HinoLocalDataRoot "" hino_invalid_data_path
    ClearErrors
    GetFullPathName $HinoRoamingDataRoot "$HinoRoamingDataRoot"
    IfErrors hino_invalid_data_path
    StrCmp $HinoRoamingDataRoot "" hino_invalid_data_path
    StrCpy $HinoDeleteAppData 1
    ; Replace the template's shell-folder cleanup below with these same
    ; known Hino namespaces under the roots the application actually uses.
    StrCpy $DeleteAppDataCheckboxState 0
    Goto hino_data_paths_ready
  hino_invalid_data_path:
    MessageBox MB_OK|MB_ICONEXCLAMATION "Cannot resolve Hino AppData paths. Uninstall stopped before removing files."
    SetErrorLevel 1
    Abort
  hino_data_paths_ready:
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $HinoDeleteAppData = 1
    ClearErrors
    IfFileExists "$HinoLocalDataRoot\hino-ai-chat\*.*" 0 +3
      RMDir /r "$HinoLocalDataRoot\hino-ai-chat"
      IfErrors hino_delete_data_failed
    IfFileExists "$HinoLocalDataRoot\${BUNDLEID}\*.*" 0 +3
      RMDir /r "$HinoLocalDataRoot\${BUNDLEID}"
      IfErrors hino_delete_data_failed
    IfFileExists "$HinoRoamingDataRoot\${BUNDLEID}\*.*" 0 +3
      RMDir /r "$HinoRoamingDataRoot\${BUNDLEID}"
      IfErrors hino_delete_data_failed
    DeleteRegKey SHCTX "${MANUPRODUCTKEY}"
    DeleteRegKey /ifempty SHCTX "${MANUKEY}"
    Goto hino_delete_data_done
  hino_delete_data_failed:
    MessageBox MB_OK|MB_ICONEXCLAMATION "Hino user data could not be fully removed. Close processes using its data and retry cleanup. Data root: $HinoLocalDataRoot"
    SetErrorLevel 1
    Abort
  hino_delete_data_done:
  ${EndIf}
!macroend
