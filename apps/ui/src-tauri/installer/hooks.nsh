; SPDX-License-Identifier: Apache-2.0
; Copyright 2026 Abdeen Industries

; Installer hooks of the Yoink installer (D-46, architecture 16). The Tauri bundler's NSIS
; template includes this file (bundle > windows > nsis > installerHooks in
; tauri.installer.conf.json) near its top and inserts the four NSIS_HOOK_* macros below into its
; install and uninstall sections.
;
; Why hooks at all: the recorder, yoinkd.exe, runs all the time, so every update and every
; uninstall meets a running yoinkd.exe whose file is locked, and the template only knows about the
; window, yoink.exe. The recorder is asked to quit (it then finishes a save and removes its tray
; icon) and only ended when it does not. Nothing here runs elevated (D-18): the installer is a
; per-user one.
;
; Whether a recorder runs is found out by path, with the Restart Manager on $INSTDIR\yoinkd.exe
; (the mechanism the template's own process check uses), not by process name: a portable copy of
; Yoink running from another folder is never asked to quit, never ended and never restarted here.
;
; Clips and exports are never touched: nothing below deletes anything under the Videos folder or
; under a clips or exports folder.

!define /ifndef YOINK_RECORDER "yoinkd.exe"
!define /ifndef YOINK_RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"
!define /ifndef YOINK_RUN_VALUE "Yoink"
; RmGetList's answer when at least one process uses the file.
!define /ifndef YOINK_ERROR_MORE_DATA 234

; Installer: yoinkd.exe was already in $INSTDIR, so this install is an update.
Var YoinkUpdate
; Installer: a recorder from $INSTDIR was running before this install stopped it.
Var YoinkRecorderWasRunning
; Result of YoinkRecorderRunning: 1 when a process runs from $INSTDIR\yoinkd.exe.
Var YoinkRunning
; Restart Manager session of YoinkRecorderRunning.
Var YoinkRmSession
; Exit code of `yoinkd.exe quit` and of the Restart Manager shutdown.
Var YoinkExitCode
; Uninstaller: the user's Run\Yoink value as it was before the uninstall, and as it is after.
Var YoinkRunBefore
Var YoinkRunAfter

; Sets ${out} to 1 when a process runs from $INSTDIR\yoinkd.exe, else 0. Asks the Restart Manager
; which processes use that file (the same calls as the template's CheckIfAppIsRunning, which
; would also prompt and end it; here the recorder is asked to quit first). Keeps $0-$3.
!macro YoinkRecorderRunning out
  Push $0
  Push $1
  Push $2
  Push $3
  StrCpy ${out} 0
  !insertmacro RestartManager_StartSession $YoinkRmSession
  ${If} $YoinkRmSession != ""
    ; Writes its result to $0.
    !insertmacro RestartManager_RegisterFile $YoinkRmSession "$INSTDIR\${YOINK_RECORDER}"
    ${If} $0 = 0
      System::Call 'RSTRTMGR::RmGetList(p $YoinkRmSession, *i .r1, *i .r2, p 0, *i .r3) i .r0'
      ${If} $0 = ${YOINK_ERROR_MORE_DATA}
        StrCpy ${out} 1
      ${EndIf}
    ${EndIf}
    !insertmacro RestartManager_EndSession $YoinkRmSession
  ${EndIf}
  Pop $3
  Pop $2
  Pop $1
  Pop $0
!macroend

; Stops a recorder running from $INSTDIR, so its file can be replaced or removed (D-46). Sets
; $YoinkRunning to 1 when one was running. First `yoinkd.exe quit --wait 10`, hidden, waited
; for: the recorder shuts down the normal way (a save in progress finishes, the tray icon goes).
; If it is still running after that (it did not answer, or it runs under another profile than
; the one `quit` reaches), the Restart Manager ends it, by path, as the template does with the
; window. If even that fails, the installer stops with a message rather than fail on a locked
; file halfway.
!macro YoinkStopRecorder
  StrCpy $YoinkRunning 0
  ${If} ${FileExists} "$INSTDIR\${YOINK_RECORDER}"
    !insertmacro YoinkRecorderRunning $YoinkRunning
  ${EndIf}
  ${If} $YoinkRunning = 1
    DetailPrint "Stopping the Yoink recorder"
    nsExec::Exec '"$INSTDIR\${YOINK_RECORDER}" quit --wait 10'
    Pop $YoinkExitCode
    DetailPrint "yoinkd.exe quit: exit code $YoinkExitCode"
    Push $YoinkRunning
    !insertmacro YoinkRecorderRunning $YoinkRunning
    ${If} $YoinkRunning = 1
      DetailPrint "The Yoink recorder did not quit; ending it"
      !insertmacro RestartManager_ShutdownFile "$INSTDIR\${YOINK_RECORDER}" $YoinkExitCode
      !insertmacro YoinkRecorderRunning $YoinkRunning
      ${If} $YoinkRunning = 1
        Abort "The Yoink recorder ($INSTDIR\${YOINK_RECORDER}) is still running. Quit it from its tray icon and try again."
      ${EndIf}
    ${EndIf}
    ; It was running.
    Pop $YoinkRunning
  ${EndIf}
!macroend

; The installer's GUI start (MUI calls it from .onGUIInit, before any page): notes whether this
; is an update and whether a recorder from the previous installation runs. Needed because the
; reinstall page may run the previous version's uninstaller ("uninstall before installing"),
; which stops the recorder and removes yoinkd.exe before NSIS_HOOK_PREINSTALL could see either.
; A silent install has no GUI and no reinstall page; NSIS_HOOK_PREINSTALL covers it alone.
!define MUI_CUSTOMFUNCTION_GUIINIT YoinkGuiInit
Function YoinkGuiInit
  StrCpy $YoinkUpdate 0
  StrCpy $YoinkRecorderWasRunning 0
  ${If} ${FileExists} "$INSTDIR\${YOINK_RECORDER}"
    StrCpy $YoinkUpdate 1
    !insertmacro YoinkRecorderRunning $YoinkRecorderWasRunning
  ${EndIf}
FunctionEnd

; Before files are copied: stop a recorder running from the install folder (D-46) and remember
; whether one ran, so NSIS_HOOK_POSTINSTALL can start it again after an update. When yoinkd.exe
; is still there, what is running now decides; when the previous version was uninstalled first
; (see YoinkGuiInit), what ran when the installer started decides.
!macro NSIS_HOOK_PREINSTALL
  ${If} ${FileExists} "$INSTDIR\${YOINK_RECORDER}"
    StrCpy $YoinkUpdate 1
    !insertmacro YoinkStopRecorder
    StrCpy $YoinkRecorderWasRunning $YoinkRunning
  ${EndIf}
!macroend

; After the files are in place: an update restarts the recorder that was running before, from
; the new yoinkd.exe, as the user and not elevated (nsis_tauri_utils::RunAsUser, as the template
; starts the window), without waiting for it. A first install starts nothing: the window starts
; the recorder itself the first time it is opened.
!macro NSIS_HOOK_POSTINSTALL
  ${If} $YoinkUpdate = 1
  ${AndIf} $YoinkRecorderWasRunning = 1
    DetailPrint "Starting the Yoink recorder again"
    nsis_tauri_utils::RunAsUser "$INSTDIR\${YOINK_RECORDER}" ""
  ${EndIf}
!macroend

; Before files are removed: the same stop as before an install, so yoinkd.exe is not locked.
; Also notes the user's autostart value for NSIS_HOOK_POSTUNINSTALL, because the template
; deletes Run\Yoink whatever it names.
!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro YoinkStopRecorder
  ReadRegStr $YoinkRunBefore HKCU "${YOINK_RUN_KEY}" "${YOINK_RUN_VALUE}"
!macroend

; After files are removed (not when the uninstaller only runs as part of an update):
; - The autostart entry: Run\Yoink must go when it starts this installation's yoinkd.exe, or
;   Windows' startup list keeps a broken entry (D-46). The template has already deleted the
;   value, whatever it named; when it named another copy (a portable Yoink elsewhere), it is put
;   back as it was.
; - Only when "Delete application data" is ticked: the settings and edits (%APPDATA%\Yoink) and
;   the cache, logs, WebView2 data and window state (%LOCALAPPDATA%\Yoink, which is also the
;   default install folder). Only the files and folders Yoink itself writes there are deleted;
;   each folder is then removed only if it is empty, so anything else a person keeps there,
;   such as a clips folder chosen inside it, survives. Other profiles (Yoink-<name>) are not
;   touched.
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    ${If} $YoinkRunBefore != ""
    ${AndIf} $YoinkRunBefore != '"$INSTDIR\${YOINK_RECORDER}"'
    ${AndIf} $YoinkRunBefore != "$INSTDIR\${YOINK_RECORDER}"
      ReadRegStr $YoinkRunAfter HKCU "${YOINK_RUN_KEY}" "${YOINK_RUN_VALUE}"
      ${If} $YoinkRunAfter == ""
        WriteRegStr HKCU "${YOINK_RUN_KEY}" "${YOINK_RUN_VALUE}" $YoinkRunBefore
      ${EndIf}
    ${Else}
      DeleteRegValue HKCU "${YOINK_RUN_KEY}" "${YOINK_RUN_VALUE}"
    ${EndIf}

    ${If} $DeleteAppDataCheckboxState = 1
      SetShellVarContext current
      ; Settings (with its .tmp and .bad siblings) and clip edits.
      Delete "$APPDATA\Yoink\settings.json*"
      RMDir /r "$APPDATA\Yoink\edits"
      RMDir "$APPDATA\Yoink"
      ; Thumbnail, waveform and preview caches, logs, WebView2 data, window state, update state.
      RMDir /r "$LOCALAPPDATA\Yoink\cache"
      RMDir /r "$LOCALAPPDATA\Yoink\logs"
      RMDir /r "$LOCALAPPDATA\Yoink\webview"
      Delete "$LOCALAPPDATA\Yoink\ui-state.json"
      ; The updater's state, with its .tmp sibling (D-57).
      Delete "$LOCALAPPDATA\Yoink\update.json*"
      RMDir "$LOCALAPPDATA\Yoink"
    ${EndIf}
  ${EndIf}
!macroend
