Unicode true
Name "QuarkRec"
RequestExecutionLevel user
InstallDir "$LOCALAPPDATA\Programs\QuarkRec"
OutFile "out\QuarkRec-Setup.exe"
Icon "quarkrec.ico"
UninstallIcon "quarkrec.ico"
SetCompressor /SOLID lzma
Page directory
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles
Section
 SetOutPath "$INSTDIR"
 File "out\QuarkRec.exe"
 WriteUninstaller "$INSTDIR\Uninstall.exe"
 CreateShortCut "$SMPROGRAMS\QuarkRec.lnk" "$INSTDIR\QuarkRec.exe"
 WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\QuarkRec" "DisplayName" "QuarkRec"
 WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\QuarkRec" "DisplayVersion" "2.0.0-alpha.1"
 WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\QuarkRec" "DisplayIcon" "$INSTDIR\QuarkRec.exe"
 WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\QuarkRec" "UninstallString" '"$INSTDIR\Uninstall.exe"'
SectionEnd
Section "Uninstall"
 Delete "$SMPROGRAMS\QuarkRec.lnk"
 Delete "$INSTDIR\QuarkRec.exe"
 Delete "$INSTDIR\Uninstall.exe"
 RMDir "$INSTDIR"
 DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\QuarkRec"
SectionEnd
