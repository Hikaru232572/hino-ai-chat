; Match lib.rs's LOCALAPPDATA/hino-ai-chat storage. Respect process-local
; AppData roots so an isolated acceptance uninstall cannot touch normal data.
Var HinoDeleteAppData
Var HinoLocalDataRoot
Var HinoRoamingDataRoot

; Delete exact paths. NSIS RMDir /r follows directory junctions.
; Argument and result use the stack (0 on success, 1 on error).
Function un.HinoRemoveDataTree
  Exch $0
  Push $1
  Push $2
  Push $3
  Push $4
  Push $5
  Push $6
  StrCpy $6 0
  System::Call 'kernel32::GetFileAttributesW(w r0)i.r3 ?e'
  Pop $4
  ${If} $3 = -1
    ${If} $4 <> 2
    ${AndIf} $4 <> 3
      StrCpy $6 1
    ${EndIf}
    Goto hino_tree_done
  ${EndIf}
  IntOp $4 $3 & 0x10 ; FILE_ATTRIBUTE_DIRECTORY
  ClearErrors
  ${If} $4 = 0
    Delete "$0"
    Goto hino_tree_check
  ${EndIf}
  IntOp $4 $3 & 0x400 ; FILE_ATTRIBUTE_REPARSE_POINT
  ${If} $4 = 0
    FindFirst $1 $2 "$0\*"
    ${IfNot} ${Errors}
      ${Do}
        ${If} $2 != "."
        ${AndIf} $2 != ".."
          Push "$0\$2"
          Call un.HinoRemoveDataTree
          Pop $5
          ${If} $5 <> 0
            StrCpy $6 1
            ${ExitDo}
          ${EndIf}
        ${EndIf}
        ClearErrors
        FindNext $1 $2
        ${If} ${Errors}
          ${ExitDo}
        ${EndIf}
      ${Loop}
      FindClose $1
    ${EndIf}
  ${EndIf}
  ${If} $6 = 0
    ClearErrors
    RMDir "$0"
  ${EndIf}
  hino_tree_check:
  ${If} ${Errors}
    StrCpy $6 1
  ${EndIf}
  hino_tree_done:
  StrCpy $0 $6
  Pop $6
  Pop $5
  Pop $4
  Pop $3
  Pop $2
  Pop $1
  Exch $0
FunctionEnd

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
    Push "$HinoLocalDataRoot\hino-ai-chat"
    Call un.HinoRemoveDataTree
    Pop $0
    StrCmp $0 0 +2
    Goto hino_delete_data_failed
    Push "$HinoLocalDataRoot\${BUNDLEID}"
    Call un.HinoRemoveDataTree
    Pop $0
    StrCmp $0 0 +2
    Goto hino_delete_data_failed
    Push "$HinoRoamingDataRoot\${BUNDLEID}"
    Call un.HinoRemoveDataTree
    Pop $0
    StrCmp $0 0 +2
    Goto hino_delete_data_failed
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
