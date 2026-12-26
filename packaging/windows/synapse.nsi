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
Var ShellBox
Var StartupBox
Var Server
Var Token
Var NodeName
Var ShellState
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
  StrCpy $ShellState ${BST_UNCHECKED}
  StrCpy $StartupState ${BST_UNCHECKED}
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

  ${NSD_CreateCheckbox} 0 86u 100% 20u "Permitir comandos remotos (quem tiver o token executa qualquer comando neste PC)"
  Pop $ShellBox
  ${NSD_SetState} $ShellBox $ShellState

  ${NSD_CreateCheckbox} 0 110u 100% 12u "Iniciar junto com o Windows"
  Pop $StartupBox
  ${NSD_SetState} $StartupBox $StartupState

  nsDialogs::Show
FunctionEnd

Function ConfigLeave
  ${NSD_GetText} $ServerInput $Server
  ${NSD_GetText} $TokenInput $Token
  ${NSD_GetText} $NameInput $NodeName
  ${NSD_GetState} $ShellBox $ShellState
  ${NSD_GetState} $StartupBox $StartupState

  ${If} $Server == ""
  ${OrIf} $Token == ""
  ${OrIf} $NodeName == ""
    MessageBox MB_ICONEXCLAMATION "Preencha servidor, token e nome."
    Abort
  ${EndIf}

  StrLen $0 $Token

  ${If} $ShellState == ${BST_CHECKED}
  ${AndIf} $0 < 24
    MessageBox MB_ICONEXCLAMATION "Comandos remotos exigem token com 24 caracteres ou mais."
    Abort
  ${EndIf}
FunctionEnd

Section
  SetOutPath "$INSTDIR"
  File "${BINARY}"
  File "${MODULE}"
  File "${SHELL}\busybox.exe"
  File "${SHELL}\busybox-LICENSE.txt"
  File "${SHELL}\busybox-NOTICE.txt"

  StrCpy $1 ""

  ${If} $ShellState == ${BST_CHECKED}
    StrCpy $1 " --allow-shell"
  ${EndIf}

  FileOpen $0 "$INSTDIR\agent.cmd" w
  FileWrite $0 "@echo off$\r$\n"
  FileWrite $0 "title Synapse Agent$\r$\n"
  FileWrite $0 "set $\"SYNAPSE_TOKEN=$Token$\"$\r$\n"
  FileWrite $0 "$\"%~dp0synapse.exe$\" agent --server $\"$Server$\" --name $\"$NodeName$\"$1$\r$\n"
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
