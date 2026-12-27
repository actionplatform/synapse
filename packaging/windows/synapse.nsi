Unicode true

!include "MUI2.nsh"
!include "nsDialogs.nsh"
!include "LogicLib.nsh"

!define APP "Synapse"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Synapse"

Name "${APP} Agent"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\${APP}"
RequestExecutionLevel user

Var ServerInput
Var TokenInput
Var NameInput
Var StartupBox
Var Server
Var Token
Var NodeName
Var StartupState

!insertmacro MUI_PAGE_WELCOME
Page custom ConfigPage ConfigLeave
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "Iniciar o agente agora"
!define MUI_FINISHPAGE_RUN_FUNCTION StartAgent
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "PortugueseBR"

Function .onInit
  StrCpy $Server "https://synapse-server.actionplatform.io"
  ReadEnvStr $NodeName COMPUTERNAME
  StrCpy $StartupState ${BST_UNCHECKED}
FunctionEnd

Function RejectUnsafe
  Exch $R0
  Push $R1
  Push $R2
  Push $R3

  StrLen $R1 $R0

  ${For} $R2 0 $R1
    StrCpy $R3 $R0 1 $R2

    ${If} $R3 == '"'
    ${OrIf} $R3 == "%"
    ${OrIf} $R3 == "&"
      MessageBox MB_ICONEXCLAMATION "Servidor, token e nome não podem ter aspas, % ou &." /SD IDOK
      Abort
    ${EndIf}
  ${Next}

  Pop $R3
  Pop $R2
  Pop $R1
  Pop $R0
FunctionEnd

Function RequireJoinToken
  StrLen $R0 $Token
  StrCpy $R1 $Token 9

  ${If} $R0 != 73
  ${OrIfNot} $R1 S== "syn_join_"
    Goto invalid
  ${EndIf}

  ${For} $R1 9 72
    StrCpy $R2 $Token 1 $R1
    StrCpy $R3 0

    ${For} $R4 0 15
      StrCpy $R5 "0123456789abcdef" 1 $R4

      ${If} $R2 S== $R5
        StrCpy $R3 1
      ${EndIf}
    ${Next}

    ${If} $R3 == 0
      Goto invalid
    ${EndIf}
  ${Next}

  Return

  invalid:
  MessageBox MB_ICONEXCLAMATION "O join token começa com syn_join_ seguido de 64 caracteres hexadecimais." /SD IDOK
  Abort
FunctionEnd

Function ConfigPage
  !insertmacro MUI_HEADER_TEXT "Configuração do agente" "Dados do servidor Synapse"

  nsDialogs::Create 1018
  Pop $0

  ${NSD_CreateLabel} 0 0 100% 10u "Endereço do servidor"
  Pop $0
  ${NSD_CreateText} 0 11u 100% 12u "$Server"
  Pop $ServerInput

  ${NSD_CreateLabel} 0 28u 100% 10u "Join token (syn_join_...)"
  Pop $0
  ${NSD_CreatePassword} 0 39u 100% 12u "$Token"
  Pop $TokenInput

  ${NSD_CreateLabel} 0 56u 100% 10u "Nome deste nó"
  Pop $0
  ${NSD_CreateText} 0 67u 100% 12u "$NodeName"
  Pop $NameInput

  ${NSD_CreateLabel} 0 86u 100% 20u "Atenção: quem tiver o token de administrador do cluster executa qualquer comando neste PC, sem sandbox."
  Pop $0

  ${NSD_CreateCheckbox} 0 110u 100% 12u "Iniciar junto com o Windows"
  Pop $StartupBox
  ${NSD_SetState} $StartupBox $StartupState

  nsDialogs::Show
FunctionEnd

Function ConfigLeave
  ${NSD_GetText} $ServerInput $Server
  ${NSD_GetText} $TokenInput $Token
  ${NSD_GetText} $NameInput $NodeName
  ${NSD_GetState} $StartupBox $StartupState

  ${If} $Server == ""
  ${OrIf} $Token == ""
  ${OrIf} $NodeName == ""
    MessageBox MB_ICONEXCLAMATION "Preencha servidor, token e nome."
    Abort
  ${EndIf}

  Push $Server
  Call RejectUnsafe
  Push $Token
  Call RejectUnsafe
  Push $NodeName
  Call RejectUnsafe
  Call RequireJoinToken
FunctionEnd

Section
  SetOutPath "$INSTDIR"
  File "${BINARY}"
  File "${MODULE}"
  File "busybox\busybox.exe"
  File "busybox\busybox-LICENSE.txt"
  File "busybox\busybox-NOTICE.txt"

  FileOpen $0 "$INSTDIR\agent.cmd" w
  FileWrite $0 "@echo off$\r$\n"
  FileWrite $0 "title Synapse Agent$\r$\n"
  FileWrite $0 "set $\"SYNAPSE_TOKEN=$Token$\"$\r$\n"
  FileWrite $0 "$\"%~dp0synapse.exe$\" agent --server $\"$Server$\" --name $\"$NodeName$\"$\r$\n"
  FileWrite $0 "pause$\r$\n"
  FileClose $0

  CreateDirectory "$SMPROGRAMS\${APP}"
  CreateShortcut "$SMPROGRAMS\${APP}\Synapse Agent.lnk" "$INSTDIR\agent.cmd"
  CreateShortcut "$SMPROGRAMS\${APP}\Desinstalar.lnk" "$INSTDIR\uninstall.exe"

  Delete "$SMSTARTUP\Synapse Agent.lnk"

  ${If} $StartupState == ${BST_CHECKED}
    CreateShortcut "$SMSTARTUP\Synapse Agent.lnk" "$INSTDIR\agent.cmd" "" "" 0 SW_SHOWMINIMIZED
  ${EndIf}

  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${APP} Agent"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" "$\"$INSTDIR\uninstall.exe$\""
SectionEnd

Function StartAgent
  ExecShell "open" "$INSTDIR\agent.cmd"
FunctionEnd

Section "Uninstall"
  Delete "$SMSTARTUP\Synapse Agent.lnk"
  Delete "$SMPROGRAMS\${APP}\Synapse Agent.lnk"
  Delete "$SMPROGRAMS\${APP}\Desinstalar.lnk"
  RMDir "$SMPROGRAMS\${APP}"
  Delete "$INSTDIR\synapse.exe"
  Delete "$INSTDIR\image-resize.wasm"
  Delete "$INSTDIR\busybox.exe"
  Delete "$INSTDIR\busybox-LICENSE.txt"
  Delete "$INSTDIR\busybox-NOTICE.txt"
  Delete "$INSTDIR\agent.cmd"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
SectionEnd
