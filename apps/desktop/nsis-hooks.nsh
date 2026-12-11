; Hooks into the NSIS installer that the Tauri bundler writes (tauri.conf.json, bundle > windows >
; nsis > installerHooks).

!define RNL_USER_PATH_SCRIPT "${__FILEDIR__}\nsis-user-path.ps1"

; Pass paths through the process environment so they are data even when they contain PowerShell syntax.
!macro RNL_UPDATE_USER_PATH ACTION
  InitPluginsDir
  File /oname=$PLUGINSDIR\rnl-user-path.ps1 "${RNL_USER_PATH_SCRIPT}"
  System::Call 'kernel32::SetEnvironmentVariableW(w "RNL_INSTALL_PATH_SCRIPT", w "$PLUGINSDIR\rnl-user-path.ps1")'
  System::Call 'kernel32::SetEnvironmentVariableW(w "RNL_INSTALL_PATH_BIN", w "$INSTDIR\bin")'
  Push $0
  Push $1
  ; Windows PowerShell can wait for input on the pipe that nsExec gives it.
  nsExec::ExecToStack /TIMEOUT=30000 '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -InputFormat None -Command "& ([scriptblock]::Create([IO.File]::ReadAllText($$env:RNL_INSTALL_PATH_SCRIPT))) $$env:RNL_INSTALL_PATH_BIN ${ACTION}"'
  Pop $0
  Pop $1
  ${If} $0 != 0
    Abort "Could not update the current user's PATH ($0). $1"
  ${EndIf}
  System::Call 'user32::SendMessageTimeoutW(p 0xffff, i 0x1a, p 0, w "Environment", i 2, i 250, *p .r0)'
  Pop $1
  Pop $0
  System::Call 'kernel32::SetEnvironmentVariableW(w "RNL_INSTALL_PATH_SCRIPT", p 0)'
  System::Call 'kernel32::SetEnvironmentVariableW(w "RNL_INSTALL_PATH_BIN", p 0)'
!macroend

; Register a candidate in modern Windows' Open With and Default Apps interfaces.
; Leave extension defaults and UserChoice intact, including during updates/uninstall.
!macro RNL_REGISTER_EXTENSION EXT
  WriteRegStr SHCTX "Software\Classes\.${EXT}\OpenWithProgids" "RNLViewer.Netlist" ""
  WriteRegStr SHCTX "Software\Rich Netlist\RNL Viewer\Capabilities\FileAssociations" ".${EXT}" "RNLViewer.Netlist"
!macroend

!macro RNL_UNREGISTER_EXTENSION EXT
  DeleteRegValue SHCTX "Software\Classes\.${EXT}\OpenWithProgids" "RNLViewer.Netlist"
  DeleteRegKey /ifempty SHCTX "Software\Classes\.${EXT}\OpenWithProgids"
!macroend

!macro NSIS_HOOK_PREINSTALL
  ${StrLoc} $0 "$INSTDIR" ";" ">"
  ${If} $0 != ""
    Abort "Choose an installation folder without semicolons to add RNL Viewer to PATH."
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  !insertmacro RNL_UPDATE_USER_PATH add
  WriteRegStr SHCTX "Software\Classes\RNLViewer.Netlist" "" "Netlist or RNL package"
  WriteRegStr SHCTX "Software\Classes\RNLViewer.Netlist\DefaultIcon" "" '$\"$INSTDIR\${RNL_MAIN_EXE}$\",0'
  WriteRegStr SHCTX "Software\Classes\RNLViewer.Netlist\shell\open\command" "" '$\"$INSTDIR\${RNL_MAIN_EXE}$\" $\"%1$\"'
  WriteRegStr SHCTX "Software\Classes\RNLViewer.Netlist\Application" "ApplicationName" "RNL Viewer"
  WriteRegStr SHCTX "Software\Rich Netlist\RNL Viewer\Capabilities" "ApplicationName" "RNL Viewer"
  WriteRegStr SHCTX "Software\Rich Netlist\RNL Viewer\Capabilities" "ApplicationDescription" "View and edit SPICE/Spectre netlists and RNL packages."
  WriteRegStr SHCTX "Software\Rich Netlist\RNL Viewer\Capabilities" "ApplicationIcon" '$\"$INSTDIR\${RNL_MAIN_EXE}$\",0'
  WriteRegStr SHCTX "Software\RegisteredApplications" "RNL Viewer" "Software\Rich Netlist\RNL Viewer\Capabilities"
  !insertmacro RNL_REGISTER_EXTENSION "sp"
  !insertmacro RNL_REGISTER_EXTENSION "spi"
  !insertmacro RNL_REGISTER_EXTENSION "spice"
  !insertmacro RNL_REGISTER_EXTENSION "cir"
  !insertmacro RNL_REGISTER_EXTENSION "ckt"
  !insertmacro RNL_REGISTER_EXTENSION "net"
  !insertmacro RNL_REGISTER_EXTENSION "netlist"
  !insertmacro RNL_REGISTER_EXTENSION "inc"
  !insertmacro RNL_REGISTER_EXTENSION "lib"
  !insertmacro RNL_REGISTER_EXTENSION "scs"
  !insertmacro RNL_REGISTER_EXTENSION "rnl"
  !insertmacro UPDATEFILEASSOC
!macroend

; The public packages that the installer put beside the program, when it was told to, go with it.
!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro RNL_UPDATE_USER_PATH remove
  RMDir /r "$INSTDIR\public-packages"
!macroend

; Uninstalling leaves nothing behind. Tauri's uninstaller keeps the install location, under
; Software\<publisher>\<product>, unless "Delete the application data" is checked, which a silent
; uninstall cannot do; an update, which runs the uninstaller with /UPDATE, still keeps it for the
; installer that follows.
!macro NSIS_HOOK_POSTUNINSTALL
  !insertmacro RNL_UNREGISTER_EXTENSION "sp"
  !insertmacro RNL_UNREGISTER_EXTENSION "spi"
  !insertmacro RNL_UNREGISTER_EXTENSION "spice"
  !insertmacro RNL_UNREGISTER_EXTENSION "cir"
  !insertmacro RNL_UNREGISTER_EXTENSION "ckt"
  !insertmacro RNL_UNREGISTER_EXTENSION "net"
  !insertmacro RNL_UNREGISTER_EXTENSION "netlist"
  !insertmacro RNL_UNREGISTER_EXTENSION "inc"
  !insertmacro RNL_UNREGISTER_EXTENSION "lib"
  !insertmacro RNL_UNREGISTER_EXTENSION "scs"
  !insertmacro RNL_UNREGISTER_EXTENSION "rnl"
  DeleteRegValue SHCTX "Software\RegisteredApplications" "RNL Viewer"
  DeleteRegKey SHCTX "Software\Classes\RNLViewer.Netlist"
  DeleteRegKey SHCTX "Software\Rich Netlist\RNL Viewer\Capabilities"
  !insertmacro UPDATEFILEASSOC
  ${If} $UpdateMode <> 1
    DeleteRegKey SHCTX "${MANUPRODUCTKEY}"
    DeleteRegKey /ifempty SHCTX "${MANUKEY}"
  ${EndIf}
!macroend
