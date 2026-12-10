; =====================================================================================================================
; AutoForum Search : installateur Windows (NSIS 3, Unicode)
;
; Construction : voir installer/build.sh (Linux, compilation croisée) ou installer/build.bat (Windows).
;   makensis -DVERSION=2.0.0 -DEXE=<AutoForumSearch.exe> -DOUTDIR=<dossier de sortie> installer/AutoForumSearch.nsi
;
; L'installation se fait pour l'utilisateur courant (aucun droit d'administrateur nécessaire), dans
; %LOCALAPPDATA%\Programs\AutoForumSearch. Les vérifications du poste et le réglage du dossier des données sont faits
; par le programme lui-même (commandes --check-system, --check-data-dir, --set-data-dir, --quit).
;
; Installation silencieuse (déploiement) :
;   AutoForumSearch-Setup-2.0.0.exe /S [/DATADIR=\\serveur\partage\AutoForum | /DATADIR=local] [/NODESKTOP] [/D=dossier]
; Codes de retour en mode silencieux : 0 installé, 2 poste incompatible (voir le rapport ci-dessous).
; =====================================================================================================================

Unicode true
ManifestDPIAware true
ManifestSupportedOS all
SetCompressor /SOLID lzma
RequestExecutionLevel user

!ifndef VERSION
  !define VERSION "2.0.0"
!endif
!ifndef EXE
  !define EXE "../target/x86_64-pc-windows-gnu/release/AutoForumSearch.exe"
!endif
!ifndef OUTDIR
  !define OUTDIR "../dist"
!endif

!define APP "AutoForum Search"
!define APPEXE "AutoForumSearch.exe"
!define APPKEY "AutoForumSearch"
!define UNINSTEXE "Desinstaller.exe"
!define UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APPKEY}"
!define REGKEY "Software\${APPKEY}"

Name "${APP}"
OutFile "${OUTDIR}/AutoForumSearch-Setup-${VERSION}.exe"
InstallDir "$LOCALAPPDATA\Programs\${APPKEY}"
InstallDirRegKey HKCU "${REGKEY}" "InstallDir"
BrandingText "${APP} ${VERSION}"
ShowInstDetails show
ShowUninstDetails show

VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=1036 "ProductName" "${APP}"
VIAddVersionKey /LANG=1036 "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=1036 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=1036 "FileDescription" "Installation d'${APP}"
VIAddVersionKey /LANG=1036 "CompanyName" "${APP}"
VIAddVersionKey /LANG=1036 "LegalCopyright" "${APP}"

!include "MUI2.nsh"
!include "nsDialogs.nsh"
!include "LogicLib.nsh"
!include "WinVer.nsh"
!include "x64.nsh"
!include "FileFunc.nsh"
!include "Sections.nsh"
!include "WinMessages.nsh"

; zone de texte en lecture seule, multiligne, avec retour à la ligne automatique (rapport de vérification)
!define __NSD_ReportText_CLASS EDIT
!define __NSD_ReportText_STYLE ${DEFAULT_STYLES}|${WS_TABSTOP}|${WS_VSCROLL}|${ES_MULTILINE}|${ES_AUTOVSCROLL}|${ES_READONLY}
!define __NSD_ReportText_EXSTYLE ${WS_EX_CLIENTEDGE}
!insertmacro __NSD_DefineControl ReportText

; ------------------------------------------------------------------------------------------------- variables

Var ChecksStatus   ; 0 : prêt, 1 : points à vérifier, 2 : point bloquant, 3 : le programme ne s'exécute pas
Var CurSource      ; dossier des données actuel : config (choisi), env (imposé), default (local)
Var CurData
Var DataMode       ; keep (inchangé), local ou network
Var DataPath
Var hReport
Var hSummary
Var hBold
Var hRadioLocal
Var hRadioNet
Var hDataEdit
Var hDataBrowse

; ------------------------------------------------------------------------------------------------- interface

!define MUI_ICON "../res/app.ico"
!define MUI_UNICON "../res/app.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "welcome.bmp"
!define MUI_HEADERIMAGE
!define MUI_HEADERIMAGE_RIGHT
!define MUI_HEADERIMAGE_BITMAP "header.bmp"
!define MUI_HEADERIMAGE_UNBITMAP "header.bmp"
!define MUI_ABORTWARNING
!define MUI_ABORTWARNING_TEXT "Voulez-vous vraiment quitter l'installation d'${APP} ?"
!define MUI_COMPONENTSPAGE_SMALLDESC

!define MUI_WELCOMEPAGE_TITLE "Installation d'${APP} ${VERSION}"
!define MUI_WELCOMEPAGE_TEXT "Moteur de recherche local pour les forums d'électronique et de réparation automobile.$\r$\n$\r$\nL'assistant va :$\r$\n  •  vérifier que ce poste a tout ce qu'il faut ;$\r$\n  •  installer l'application pour votre compte (aucun droit d'administrateur nécessaire) ;$\r$\n  •  enregistrer l'emplacement de la base de données, par exemple sur un disque réseau partagé entre plusieurs postes.$\r$\n$\r$\nCliquez sur Suivant pour continuer."
!insertmacro MUI_PAGE_WELCOME
Page custom ChecksPage ChecksLeave
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
Page custom DataPage DataLeave
!define MUI_FINISHPAGE_NOAUTOCLOSE
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_TITLE "${APP} est installé"
!define MUI_FINISHPAGE_TEXT "L'application est prête.$\r$\n$\r$\nVous pourrez changer à tout moment l'emplacement de la base avec le bouton « Données » de l'application."
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APPEXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Lancer ${APP}"
!define MUI_FINISHPAGE_SHOWREADME "$INSTDIR\LISEZMOI.txt"
!define MUI_FINISHPAGE_SHOWREADME_TEXT "Afficher le fichier LISEZMOI"
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "French"

; ------------------------------------------------------------------------------------------------- outils

; Découpe la ligne $R0 « ÉTAT|texte » (fin de ligne retirée) : $R1 = ÉTAT, $R2 = texte. Utilise $R3 à $R5.
!macro SPLIT_LINE_FN PREFIX
Function ${PREFIX}SplitLine
  ${Do}
    StrCpy $R3 $R0 1 -1
    ${If} $R3 == "$\r"
    ${OrIf} $R3 == "$\n"
      StrCpy $R0 $R0 -1
    ${Else}
      ${ExitDo}
    ${EndIf}
  ${Loop}
  StrCpy $R1 ""
  StrCpy $R2 $R0
  StrLen $R4 $R0
  StrCpy $R5 0
  ${DoWhile} $R5 < $R4
    StrCpy $R3 $R0 1 $R5
    ${If} $R3 == "|"
      StrCpy $R1 $R0 $R5
      IntOp $R5 $R5 + 1
      StrCpy $R2 $R0 "" $R5
      ${ExitDo}
    ${EndIf}
    IntOp $R5 $R5 + 1
  ${Loop}
FunctionEnd
!macroend
!insertmacro SPLIT_LINE_FN ""

; Argument de ligne de commande entre guillemets : une barre oblique inverse finale est doublée, sinon elle
; protégerait le guillemet fermant (« "Z:\" »). Entrée $R0, sortie $R1.
Function QuoteArg
  StrCpy $R1 $R0
  StrCpy $R2 $R0 1 -1
  ${If} $R2 == "\"
    StrCpy $R1 "$R0\"
  ${EndIf}
  StrCpy $R1 '"$R1"'
FunctionEnd

; Vérification du poste par le programme : écrit checks.txt et calcule $ChecksStatus.
Function RunChecks
  StrCpy $ChecksStatus 0
  Delete "$PLUGINSDIR\checks.txt"
  ClearErrors
  ExecWait '"$PLUGINSDIR\afs.exe" --check-system --out "$PLUGINSDIR\checks.txt"' $0
  ${If} ${Errors}
  ${OrIfNot} ${FileExists} "$PLUGINSDIR\checks.txt"
    StrCpy $ChecksStatus 3
    Return
  ${EndIf}
  FileOpen $1 "$PLUGINSDIR\checks.txt" r
  ${Do}
    ClearErrors
    FileReadUTF16LE $1 $R0
    ${IfThen} ${Errors} ${|} ${ExitDo} ${|}
    Call SplitLine
    ${If} $R1 == "ERR"
      StrCpy $ChecksStatus 2
    ${ElseIf} $R1 == "WARN"
    ${AndIf} $ChecksStatus < 1
      StrCpy $ChecksStatus 1
    ${EndIf}
  ${Loop}
  FileClose $1
FunctionEnd

; Dossier des données enregistré sur ce poste (mise à jour de l'application).
Function ReadCurrentDataDir
  StrCpy $CurSource "default"
  StrCpy $CurData ""
  Delete "$PLUGINSDIR\getdata.txt"
  ExecWait '"$PLUGINSDIR\afs.exe" --get-data-dir --out "$PLUGINSDIR\getdata.txt"' $0
  ClearErrors
  FileOpen $1 "$PLUGINSDIR\getdata.txt" r
  ${IfThen} ${Errors} ${|} Return ${|}
  ${Do}
    ClearErrors
    FileReadUTF16LE $1 $R0
    ${IfThen} ${Errors} ${|} ${ExitDo} ${|}
    Call SplitLine
    ${If} $R1 == "SOURCE"
      StrCpy $CurSource $R2
    ${ElseIf} $R1 == "DATA"
      StrCpy $CurData $R2
    ${EndIf}
  ${Loop}
  FileClose $1
FunctionEnd

; ------------------------------------------------------------------------------------------------- page « Vérification du poste »

Function AppendReport ; ajoute la ligne $R2 au rapport
  SendMessage $hReport ${EM_SETSEL} -1 -1
  SendMessage $hReport ${EM_REPLACESEL} 0 "STR:$R2$\r$\n"
FunctionEnd

Function FillChecks
  ${NSD_SetText} $hReport ""
  ${If} $ChecksStatus == 3
    StrCpy $R2 "[BLOQUANT]  Le programme ne peut pas s'exécuter sur ce poste. Il a peut-être été bloqué par l'antivirus, ou cette version de Windows n'est pas compatible (Windows 10 ou 11, 64 bits)."
    Call AppendReport
  ${Else}
    FileOpen $1 "$PLUGINSDIR\checks.txt" r
    ${Do}
      ClearErrors
      FileReadUTF16LE $1 $R0
      ${IfThen} ${Errors} ${|} ${ExitDo} ${|}
      Call SplitLine
      ${If} $R1 == "OK"
        StrCpy $R2 "[OK]  $R2"
      ${ElseIf} $R1 == "WARN"
        StrCpy $R2 "[À VÉRIFIER]  $R2"
      ${ElseIf} $R1 == "ERR"
        StrCpy $R2 "[BLOQUANT]  $R2"
      ${Else}
        StrCpy $R2 "[INFO]  $R2"
      ${EndIf}
      Call AppendReport
    ${Loop}
    FileClose $1
  ${EndIf}
  SendMessage $hReport ${EM_SETSEL} 0 0
  SendMessage $hReport ${EM_SCROLLCARET} 0 0
  GetDlgItem $0 $HWNDPARENT 1 ; bouton « Suivant »
  ${If} $ChecksStatus >= 2
    ${NSD_SetText} $hSummary "Installation impossible : corrigez les points [BLOQUANT] ci-dessous."
    SetCtlColors $hSummary "B91C1C" "transparent"
    EnableWindow $0 0
  ${ElseIf} $ChecksStatus == 1
    ${NSD_SetText} $hSummary "Ce poste peut recevoir ${APP} : lisez les points [À VÉRIFIER]."
    SetCtlColors $hSummary "B45309" "transparent"
    EnableWindow $0 1
  ${Else}
    ${NSD_SetText} $hSummary "Ce poste a tout ce qu'il faut : aucun composant à ajouter."
    SetCtlColors $hSummary "15803D" "transparent"
    EnableWindow $0 1
  ${EndIf}
FunctionEnd

Function OnRecheck
  Pop $0
  Call RunChecks
  Call FillChecks
FunctionEnd

Function ChecksPage
  !insertmacro MUI_HEADER_TEXT "Vérification du poste" "Ce poste a-t-il tout ce qu'il faut pour faire fonctionner ${APP} ?"
  nsDialogs::Create 1018
  Pop $0
  ${If} $0 == error
    Abort
  ${EndIf}
  ${NSD_CreateLabel} 0 0 100% 12u ""
  Pop $hSummary
  CreateFont $hBold "$(^Font)" "$(^FontSize)" 700
  SendMessage $hSummary ${WM_SETFONT} $hBold 1
  ${NSD_CreateReportText} 0 15u 100% 105u ""
  Pop $hReport
  ${NSD_CreateButton} 0 125u 64u 14u "&Revérifier"
  Pop $0
  ${NSD_OnClick} $0 OnRecheck
  ${NSD_CreateLabel} 70u 127u 230u 12u "Un point corrigé ? Relancez la vérification."
  Pop $0
  Call FillChecks
  nsDialogs::Show
FunctionEnd

Function ChecksLeave
  ${If} $ChecksStatus >= 2
    Abort
  ${EndIf}
FunctionEnd

; ------------------------------------------------------------------------------------------------- page « Dossier des données »

Function OnDataRadio
  Pop $0
  ${NSD_GetState} $hRadioNet $0
  ${If} $0 == ${BST_CHECKED}
    EnableWindow $hDataEdit 1
    EnableWindow $hDataBrowse 1
  ${Else}
    EnableWindow $hDataEdit 0
    EnableWindow $hDataBrowse 0
  ${EndIf}
FunctionEnd

Function OnDataBrowse
  Pop $0
  ${NSD_GetText} $hDataEdit $1
  nsDialogs::SelectFolderDialog "Dossier des données d'${APP} (par exemple sur un disque réseau)" "$1"
  Pop $0
  ${If} $0 != error
  ${AndIf} $0 != ""
    ${NSD_SetText} $hDataEdit $0
  ${EndIf}
FunctionEnd

Function DataPage
  !insertmacro MUI_HEADER_TEXT "Dossier des données" "Où enregistrer la base de recherche (sites, messages collectés, réglages) ?"
  nsDialogs::Create 1018
  Pop $0
  ${If} $0 == error
    Abort
  ${EndIf}
  ${NSD_CreateLabel} 0 0 100% 26u "Plusieurs postes peuvent partager la même base : placez-la dans un dossier sur un disque réseau et indiquez ce même dossier à l'installation de chaque poste."
  Pop $0
  ${NSD_CreateFirstRadioButton} 0 30u 100% 12u "Dossier local, sur ce poste uniquement"
  Pop $hRadioLocal
  ${NSD_OnClick} $hRadioLocal OnDataRadio
  ${NSD_CreateLabel} 12u 43u 288u 10u "$LOCALAPPDATA\${APPKEY}\data"
  Pop $0
  SetCtlColors $0 "64748B" "transparent"
  ${NSD_CreateAdditionalRadioButton} 0 58u 100% 12u "Dossier partagé sur le réseau (base commune à plusieurs postes)"
  Pop $hRadioNet
  ${NSD_OnClick} $hRadioNet OnDataRadio
  ${NSD_CreateText} 12u 73u 222u 13u ""
  Pop $hDataEdit
  ${NSD_CreateButton} 238u 72u 62u 15u "&Parcourir..."
  Pop $hDataBrowse
  ${NSD_OnClick} $hDataBrowse OnDataBrowse
  ${NSD_CreateLabel} 12u 90u 288u 26u "Exemple : \\serveur\partage\AutoForum. Le chemin réseau complet est préférable à une lettre de lecteur (Z:\...), qui peut être différente d'un poste à l'autre. Le dossier est vérifié en cliquant sur Suivant."
  Pop $0
  SetCtlColors $0 "64748B" "transparent"
  ${If} $CurSource == "env"
    ${NSD_CreateLabel} 0 120u 100% 20u "Remarque : sur ce poste, la variable d'environnement AFS_DATA_DIR impose le dossier $CurData."
    Pop $0
  ${ElseIf} $CurSource == "config"
    ${NSD_CreateLabel} 0 120u 100% 20u "Réglage actuel de ce poste : $CurData"
    Pop $0
  ${EndIf}
  ; valeurs proposées : choix déjà fait sur cette page, sinon réglage actuel
  ${If} $DataMode == "network"
    ${NSD_Check} $hRadioNet
    ${NSD_SetText} $hDataEdit $DataPath
  ${ElseIf} $DataMode == "local"
    ${NSD_Check} $hRadioLocal
  ${ElseIf} $CurSource == "config"
    ${NSD_Check} $hRadioNet
    ${NSD_SetText} $hDataEdit $CurData
  ${Else}
    ${NSD_Check} $hRadioLocal
  ${EndIf}
  Push $0
  Call OnDataRadio
  nsDialogs::Show
FunctionEnd

; Vérifie le dossier $DataPath : $R6 chemin normalisé, $R7 état (0 bon, 1 à vérifier, 2 inaccessible, 3 invalide),
; $R8 chemin réseau complet (lettre de lecteur réseau), $R9 messages.
Function CheckDataPath
  StrCpy $R6 $DataPath
  StrCpy $R7 0
  StrCpy $R8 ""
  StrCpy $R9 ""
  StrCpy $R0 $DataPath
  Call QuoteArg
  Delete "$PLUGINSDIR\datacheck.txt"
  ExecWait '"$PLUGINSDIR\afs.exe" --check-data-dir $R1 --out "$PLUGINSDIR\datacheck.txt"' $0
  ClearErrors
  FileOpen $1 "$PLUGINSDIR\datacheck.txt" r
  ${If} ${Errors}
    StrCpy $R7 2
    StrCpy $R9 "Le dossier n'a pas pu être vérifié."
    Return
  ${EndIf}
  ${Do}
    ClearErrors
    FileReadUTF16LE $1 $R0
    ${IfThen} ${Errors} ${|} ${ExitDo} ${|}
    Call SplitLine
    ${If} $R1 == "PATH"
      StrCpy $R6 $R2
    ${ElseIf} $R1 == "UNC"
      StrCpy $R8 $R2
    ${ElseIf} $R1 == "OK"
      StrCpy $R9 "$R9$R2$\r$\n$\r$\n"
    ${ElseIf} $R1 == "WARN"
      StrCpy $R9 "$R9$R2$\r$\n$\r$\n"
      ${IfThen} $R7 < 1 ${|} StrCpy $R7 1 ${|}
    ${ElseIf} $R1 == "ERR"
      StrCpy $R9 "$R9$R2$\r$\n$\r$\n"
      StrCpy $R7 2
    ${EndIf}
  ${Loop}
  FileClose $1
  ${If} $0 == 2
    StrCpy $R7 3
  ${EndIf}
FunctionEnd

Function DataLeave
  ${NSD_GetState} $hRadioNet $0
  ${If} $0 != ${BST_CHECKED}
    StrCpy $DataMode "local"
    Return
  ${EndIf}
  ${NSD_GetText} $hDataEdit $DataPath
  ${If} $DataPath == ""
    MessageBox MB_ICONEXCLAMATION|MB_OK "Indiquez le dossier partagé (par exemple \\serveur\partage\AutoForum), ou choisissez le dossier local."
    Abort
  ${EndIf}
  Call CheckDataPath
  ${If} $R7 == 3
    MessageBox MB_ICONEXCLAMATION|MB_OK "$R9"
    Abort
  ${EndIf}
  StrCpy $DataPath $R6
  ${If} $R8 != ""
    MessageBox MB_YESNO|MB_ICONQUESTION "Le dossier $R6 est sur une lettre de lecteur réseau, qui peut être différente sur les autres postes.$\r$\n$\r$\nUtiliser plutôt son chemin réseau complet ?$\r$\n$R8" IDNO data_keep_letter
    StrCpy $DataPath $R8
    ${NSD_SetText} $hDataEdit $R8
    data_keep_letter:
  ${EndIf}
  ${If} $R7 == 2
    MessageBox MB_YESNO|MB_ICONEXCLAMATION "$R9Enregistrer quand même ce dossier ? Vous pourrez le corriger dans l'application (bouton « Données »)." IDYES data_ok
    Abort
  ${ElseIf} $R7 == 1
    MessageBox MB_OKCANCEL|MB_ICONINFORMATION "$R9Continuer avec ce dossier ?" IDOK data_ok
    Abort
  ${EndIf}
  data_ok:
  StrCpy $DataMode "network"
FunctionEnd

; ------------------------------------------------------------------------------------------------- installation

; Ferme l'application si elle est ouverte (le programme attend la fin de son processus).
Function CloseRunningApp
  close_retry:
  ExecWait '"$PLUGINSDIR\afs.exe" --quit --out "$PLUGINSDIR\quit.txt"' $0
  ${If} $0 != 0
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "${APP} est ouvert et ne s'est pas fermé.$\r$\n$\r$\nFermez-le (bouton « Quitter » de l'application), puis cliquez sur Recommencer." /SD IDCANCEL IDRETRY close_retry
    Abort "Installation annulée : ${APP} est toujours ouvert."
  ${EndIf}
FunctionEnd

; Enregistre le dossier des données choisi (et y crée la base si besoin), avec compte rendu dans le détail.
Function ApplyDataDir
  ${If} $DataMode == "keep"
    Return
  ${EndIf}
  ${If} $DataMode == "local"
    ${IfThen} $CurSource != "config" ${|} Return ${|}
    StrCpy $R0 "local"
  ${Else}
    StrCpy $R0 $DataPath
  ${EndIf}
  DetailPrint "Dossier des données : $R0"
  Call QuoteArg
  Delete "$PLUGINSDIR\setdata.txt"
  ExecWait '"$INSTDIR\${APPEXE}" --set-data-dir $R1 --out "$PLUGINSDIR\setdata.txt"' $0
  ClearErrors
  FileOpen $1 "$PLUGINSDIR\setdata.txt" r
  ${IfNot} ${Errors}
    ${Do}
      ClearErrors
      FileReadUTF16LE $1 $R0
      ${IfThen} ${Errors} ${|} ${ExitDo} ${|}
      Call SplitLine
      ${If} $R1 == "OK"
      ${OrIf} $R1 == "WARN"
      ${OrIf} $R1 == "ERR"
        DetailPrint "  $R2"
      ${EndIf}
    ${Loop}
    FileClose $1
  ${EndIf}
  ${If} $0 != 0
    MessageBox MB_ICONEXCLAMATION|MB_OK "Le dossier des données n'a pas pu être enregistré (détail dans la fenêtre d'installation).$\r$\nVous pourrez le choisir dans l'application, avec le bouton « Données »." /SD IDOK
  ${EndIf}
FunctionEnd

Section "!${APP}" SecApp
  SectionIn RO
  SetOutPath "$INSTDIR"
  DetailPrint "Fermeture d'${APP} s'il est ouvert..."
  Call CloseRunningApp
  SetOverwrite on
  File "/oname=${APPEXE}" "${EXE}"
  File "LISEZMOI.txt"
  WriteUninstaller "$INSTDIR\${UNINSTEXE}"
  Call ApplyDataDir
  ; « Applications installées » de Windows
  WriteRegStr HKCU "${REGKEY}" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayName" "${APP}"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTKEY}" "Publisher" "${APP}"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayIcon" "$INSTDIR\${APPEXE},0"
  WriteRegStr HKCU "${UNINSTKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTKEY}" "UninstallString" '"$INSTDIR\${UNINSTEXE}"'
  WriteRegStr HKCU "${UNINSTKEY}" "QuietUninstallString" '"$INSTDIR\${UNINSTEXE}" /S'
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINSTKEY}" "EstimatedSize" "$0"
SectionEnd

Section "Raccourci sur le Bureau" SecDesktop
  CreateShortcut "$DESKTOP\${APP}.lnk" "$INSTDIR\${APPEXE}" "" "$INSTDIR\${APPEXE}" 0
SectionEnd

Section "Raccourci dans le menu Démarrer" SecStartMenu
  CreateShortcut "$SMPROGRAMS\${APP}.lnk" "$INSTDIR\${APPEXE}" "" "$INSTDIR\${APPEXE}" 0
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecApp} "Le programme (autonome : aucun autre composant à installer)."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecDesktop} "Icône ${APP} sur le Bureau."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecStartMenu} "${APP} dans le menu Démarrer."
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Function .onInit
  ${IfNot} ${AtLeastWin10}
    MessageBox MB_ICONSTOP|MB_OK "${APP} nécessite Windows 10 ou Windows 11." /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP|MB_OK "${APP} nécessite une version 64 bits de Windows." /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}
  ${If} ${IsNativeARM64}
  ${AndIfNot} ${AtLeastWin11}
    MessageBox MB_ICONSTOP|MB_OK "Sur un processeur ARM, ${APP} nécessite Windows 11." /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}
  InitPluginsDir
  File "/oname=$PLUGINSDIR\afs.exe" "${EXE}"
  StrCpy $DataMode "keep"
  Call ReadCurrentDataDir
  ; options de la ligne de commande
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/DATADIR=" $R1
  ${IfNot} ${Errors}
  ${AndIf} $R1 != ""
    ${If} $R1 == "local"
      StrCpy $DataMode "local"
    ${Else}
      StrCpy $DataMode "network"
      StrCpy $DataPath $R1
    ${EndIf}
  ${EndIf}
  ClearErrors
  ${GetOptions} $R0 "/NODESKTOP" $R1
  ${IfNot} ${Errors}
    !insertmacro UnselectSection ${SecDesktop}
  ${EndIf}
  Call RunChecks
  ${If} ${Silent}
  ${AndIf} $ChecksStatus >= 2
    SetErrorLevel 2
    Abort
  ${EndIf}
FunctionEnd

; ------------------------------------------------------------------------------------------------- désinstallation

Section "Uninstall"
  ${If} ${FileExists} "$INSTDIR\${APPEXE}"
    DetailPrint "Fermeture d'${APP} s'il est ouvert..."
    un_close_retry:
    ExecWait '"$INSTDIR\${APPEXE}" --quit' $0
    ${If} $0 != 0
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "${APP} est ouvert et ne s'est pas fermé.$\r$\n$\r$\nFermez-le (bouton « Quitter »), puis cliquez sur Recommencer." /SD IDCANCEL IDRETRY un_close_retry
      Abort "Désinstallation annulée : ${APP} est toujours ouvert."
    ${EndIf}
  ${EndIf}
  Delete "$INSTDIR\${APPEXE}"
  Delete "$INSTDIR\LISEZMOI.txt"
  Delete "$INSTDIR\${UNINSTEXE}"
  RMDir "$INSTDIR"
  Delete "$DESKTOP\${APP}.lnk"
  Delete "$SMPROGRAMS\${APP}.lnk"
  DeleteRegKey HKCU "${UNINSTKEY}"
  DeleteRegKey HKCU "${REGKEY}"
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Supprimer aussi les réglages, le journal et l'éventuelle base locale de ce poste ?$\r$\n$\r$\n  $APPDATA\${APPKEY}$\r$\n  $LOCALAPPDATA\${APPKEY}$\r$\n$\r$\nUne base placée sur un disque réseau n'est jamais supprimée." /SD IDNO IDNO un_keep_data
    RMDir /r "$APPDATA\${APPKEY}"
    RMDir /r "$LOCALAPPDATA\${APPKEY}"
    DetailPrint "Réglages et données de ce poste supprimés."
  un_keep_data:
SectionEnd
