; The separately downloaded VOICEVOX ONNX Runtime imports the x64 VC runtime.
; Resolve it on the build machine so current-user installs also work offline.
!tempfile CRT_PATH_FILE
!system 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File "${__FILEDIR__}\crt-path.ps1" "${CRT_PATH_FILE}"' = 0
!define /file CRT_PATH "${CRT_PATH_FILE}"
!delfile "${CRT_PATH_FILE}"

!macro NSIS_HOOK_POSTINSTALL
  SetOutPath "$INSTDIR"
  File "${CRT_PATH}\msvcp140.dll"
  File "${CRT_PATH}\vcruntime140.dll"
  File "${CRT_PATH}\vcruntime140_1.dll"
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  Delete "$INSTDIR\msvcp140.dll"
  Delete "$INSTDIR\vcruntime140.dll"
  Delete "$INSTDIR\vcruntime140_1.dll"
!macroend
