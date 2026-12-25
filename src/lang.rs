use serde::{Deserialize, Serialize};

/// Supported UI & engine languages, matching the original 5-language set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    En,
    Es,
    Fr,
    Ja,
    De,
}

impl Language {
    pub const ALL: [Self; 5] = [Self::En, Self::Es, Self::Fr, Self::Ja, Self::De];

    pub const fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Es => "es",
            Self::Fr => "fr",
            Self::Ja => "ja",
            Self::De => "de",
        }
    }

    pub const fn native_name(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::Es => "Español",
            Self::Fr => "Français",
            Self::Ja => "日本語",
            Self::De => "Deutsch",
        }
    }

    pub fn from_code(code: &str) -> Self {
        match code.trim().to_ascii_lowercase().as_str() {
            "es" => Self::Es,
            "fr" => Self::Fr,
            "ja" => Self::Ja,
            "de" => Self::De,
            _ => Self::En,
        }
    }

    const fn index(self) -> usize {
        match self {
            Self::En => 0,
            Self::Es => 1,
            Self::Fr => 2,
            Self::Ja => 3,
            Self::De => 4,
        }
    }

    /// Look up a localized string by key.
    pub fn t(self, key: &str) -> &'static str {
        lookup(key).map_or_else(|| fallback_key(key), |arr| arr[self.index()])
    }

    /// Format a localized string containing `{0}`, `{1}`, `{2}`, `{3}`, `{4}` placeholders.
    pub fn fmt(self, key: &str, args: &[&str]) -> String {
        let mut out = self.t(key).to_owned();
        for (idx, val) in args.iter().enumerate() {
            let token = format!("{{{idx}}}");
            out = out.replace(&token, val);
        }
        out
    }
}

fn fallback_key(_key: &str) -> &'static str {
    ""
}

fn lookup(key: &str) -> Option<[&'static str; 5]> {
    // Column order: En, Es, Fr, Ja, De
    let row = match key {
        // ---------- Interface ----------
        "language" => ["Language", "Idioma", "Langue", "言語", "Sprache"],
        "chooseLanguage" => [
            "Choose the interface language:",
            "Elige el idioma de la interfaz:",
            "Choisissez la langue de l’interface :",
            "表示言語を選択してください:",
            "Sprache der Oberfläche wählen:",
        ],
        "ok" => ["OK", "Aceptar", "OK", "OK", "OK"],
        "cancel" => ["Cancel", "Cancelar", "Annuler", "キャンセル", "Abbrechen"],
        "close" => ["Close", "Cerrar", "Fermer", "閉じる", "Schließen"],
        "keys" => ["Keys", "Claves", "Clés", "キー", "Schlüssel"],
        "keysReady" => [
            "Keys ready",
            "Claves listas",
            "Clés prêtes",
            "キー準備完了",
            "Schlüssel bereit",
        ],
        "keysMissing" => [
            "prod.keys not set",
            "Falta prod.keys",
            "prod.keys manquant",
            "prod.keys 未設定",
            "prod.keys fehlt",
        ],
        "keysConfigure" => [
            "Configure keys",
            "Configurar claves",
            "Configurer les clés",
            "キーを設定",
            "Schlüssel konfigurieren",
        ],
        "keysAutoDetect" => [
            "Auto-detect",
            "Detectar",
            "Détecter",
            "自動検出",
            "Automatisch suchen",
        ],
        "keysHint" => [
            "Provide prod.keys (and optional title.keys) dumped from your own console. Switch 2 .nup and .nx files do not need keys.",
            "Indica prod.keys (y opcionalmente title.keys) extraídos de tu consola. Los archivos .nup y .nx de Switch 2 no necesitan claves.",
            "Fournissez prod.keys (et title.keys en option) extraits de votre console. Les fichiers Switch 2 .nup et .nx n’ont pas besoin de clés.",
            "ご自身の本体からダンプした prod.keys (および任意の title.keys) を指定してください。Switch 2 の .nup / .nx にはキー不要です。",
            "Gib prod.keys (und optional title.keys) aus deiner eigenen Konsole an. Switch-2-.nup- und .nx-Dateien benötigen keine Schlüssel.",
        ],
        "titleKeysOpt" => [
            "title.keys (optional)",
            "title.keys (opcional)",
            "title.keys (facultatif)",
            "title.keys (任意)",
            "title.keys (optional)",
        ],
        "browse" => [
            "Browse...",
            "Examinar...",
            "Parcourir...",
            "参照...",
            "Durchsuchen...",
        ],
        "clear" => ["Clear", "Limpiar", "Effacer", "クリア", "Leeren"],
        "tabExtract" => ["Extract", "Extraer", "Extraire", "展開", "Extrahieren"],
        "tabConvert" => ["Convert", "Convertir", "Convertir", "変換", "Konvertieren"],
        "tabFirmware" => [
            "Firmware",
            "Firmware",
            "Firmware",
            "ファームウェア",
            "Firmware",
        ],
        "extractSubtitle" => [
            "Unpack ExeFS, RomFS (with updates applied), control data, and DLC from Switch & Switch 2 dumps.",
            "Extrae ExeFS, RomFS (con el update aplicado), datos de control y DLC de dumps de Switch y Switch 2.",
            "Extrayez ExeFS, RomFS (avec mise à jour appliquée), données de contrôle et DLC de dumps Switch et Switch 2.",
            "Switch / Switch 2 ダンプから ExeFS、RomFS (アップデート適用済み)、制御データ、DLC を展開します。",
            "Entpacke ExeFS, RomFS (mit angewendetem Update), Steuerdaten und DLC aus Switch- & Switch-2-Dumps.",
        ],
        "convertSubtitle" => [
            "Batch convert between NSP, NSZ, XCI, XCZ, Switch 2 NUP, and deduplicated NX archives.",
            "Convierte por lotes entre NSP, NSZ, XCI, XCZ, NUP de Switch 2 y archivos NX deduplicados.",
            "Convertissez par lots entre NSP, NSZ, XCI, XCZ, NUP Switch 2 et archives NX dédupliquées.",
            "NSP、NSZ、XCI、XCZ、Switch 2 NUP、重複排除 NX アーカイブを一括変換します。",
            "Stapelkonvertierung zwischen NSP, NSZ, XCI, XCZ, Switch-2-NUP und deduplizierten NX-Archiven.",
        ],
        "game" => [
            "Game sources",
            "Archivos del juego",
            "Fichiers du jeu",
            "ゲームソース",
            "Spieldateien",
        ],
        "baseGame" => [
            "Base game",
            "Juego base",
            "Jeu de base",
            "ベースゲーム",
            "Basisspiel",
        ],
        "update" => ["Update", "Update", "Mise à jour", "アップデート", "Update"],
        "dlc" => ["DLC", "DLC", "DLC", "DLC", "DLC"],
        "add" => [
            "Add files...",
            "Añadir archivos...",
            "Ajouter des fichiers...",
            "ファイルを追加...",
            "Dateien hinzufügen...",
        ],
        "addFolder" => [
            "Add folder...",
            "Añadir carpeta...",
            "Ajouter un dossier...",
            "フォルダーを追加...",
            "Ordner hinzufügen...",
        ],
        "remove" => ["Remove", "Quitar", "Retirer", "削除", "Entfernen"],
        "clearList" => [
            "Clear list",
            "Vaciar lista",
            "Vider la liste",
            "リストをクリア",
            "Liste leeren",
        ],
        "output" => ["Output", "Salida", "Sortie", "出力", "Ausgabe"],
        "folder" => ["Folder", "Carpeta", "Dossier", "フォルダー", "Ordner"],
        "nacpIcons" => [
            "control.nacp + icons",
            "control.nacp + iconos",
            "control.nacp + icônes",
            "control.nacp + アイコン",
            "control.nacp + Symbole",
        ],
        "presetAll" => ["All", "Todo", "Tout", "すべて", "Alle"],
        "presetExeRom" => [
            "ExeFS + RomFS",
            "ExeFS + RomFS",
            "ExeFS + RomFS",
            "ExeFS + RomFS",
            "ExeFS + RomFS",
        ],
        "presetRomOnly" => [
            "RomFS only",
            "Solo RomFS",
            "RomFS seul",
            "RomFS のみ",
            "Nur RomFS",
        ],
        "presetExeOnly" => [
            "ExeFS only",
            "Solo ExeFS",
            "ExeFS seul",
            "ExeFS のみ",
            "Nur ExeFS",
        ],
        "selectiveFilter" => [
            "Selective path filter (optional)",
            "Filtro selectivo de rutas (opcional)",
            "Filtre sélectif de chemins (facultatif)",
            "選択的パスフィルター (任意)",
            "Selektiver Pfadfilter (optional)",
        ],
        "selectiveFilterHint" => [
            "Comma-separated folders or globs, e.g. Actor/, Movie/*.mp4, main.npdm (empty = all)",
            "Carpetas o patrones separados por comas, ej. Actor/, Movie/*.mp4, main.npdm (vacío = todo)",
            "Dossiers ou motifs séparés par des virgules, ex. Actor/, Movie/*.mp4 (vide = tout)",
            "カンマ区切りのフォルダーやワイルドカード 例: Actor/, Movie/*.mp4 (空 = すべて)",
            "Kommagetrennte Ordner oder Muster, z. B. Actor/, Movie/*.mp4 (leer = alles)",
        ],
        "errNoSelection" => [
            "Select at least one component to extract (ExeFS, RomFS, control.nacp, or DLC).",
            "Selecciona al menos un componente para extraer (ExeFS, RomFS, control.nacp o DLC).",
            "Sélectionnez au moins un élément à extraire (ExeFS, RomFS, control.nacp ou DLC).",
            "展開する項目 (ExeFS、RomFS、control.nacp、DLC) を 1 つ以上選択してください。",
            "Wähle mindestens eine Komponente zum Extrahieren aus (ExeFS, RomFS, control.nacp oder DLC).",
        ],
        "extractBtn" => ["Extract", "Extraer", "Extraire", "展開", "Extrahieren"],
        "filesGroup" => [
            "Queue — drag files or folders anywhere into the window",
            "Cola — arrastra archivos o carpetas a la ventana",
            "File d’attente — glissez fichiers ou dossiers dans la fenêtre",
            "キュー — ファイルやフォルダーをウィンドウにドラッグ",
            "Warteschlange — Dateien oder Ordner ins Fenster ziehen",
        ],
        "emptyDlcHint" => [
            "No DLC files added. Add files or drag them onto this window.",
            "No hay DLC añadidos. Añade archivos o arrástralos a esta ventana.",
            "Aucun DLC ajouté. Ajoutez des fichiers ou glissez-les dans cette fenêtre.",
            "DLC ファイルは未追加です。追加するか、このウィンドウにドラッグしてください。",
            "Keine DLC-Dateien hinzugefügt. Dateien hinzufügen oder hierher ziehen.",
        ],
        "emptyQueueHint" => [
            "Queue is empty. Add files or folders, or drop them anywhere in this window.",
            "La cola está vacía. Añade archivos o carpetas, o suéltalos en esta ventana.",
            "La file est vide. Ajoutez des fichiers ou dossiers, ou déposez-les dans cette fenêtre.",
            "キューは空です。ファイルやフォルダーを追加するか、ここにドロップしてください。",
            "Warteschlange ist leer. Dateien oder Ordner hinzufügen oder ins Fenster ziehen.",
        ],
        "dropOverlay" => [
            "Drop files to add to the current workspace (.keys files configure keys automatically)",
            "Suelta archivos para añadirlos a esta pestaña (los .keys configuran las claves automáticamente)",
            "Déposez des fichiers pour les ajouter ici (les .keys configurent automatiquement les clés)",
            "ここにドロップして追加 (.keys ファイルは自動的にキーへ設定されます)",
            "Dateien hier ablegen (.keys-Dateien werden automatisch als Schlüssel übernommen)",
        ],
        "toNsp" => [
            "to NSP (XCI → NSP, NSZ → NSP)",
            "a NSP (XCI → NSP, NSZ → NSP)",
            "en NSP (XCI → NSP, NSZ → NSP)",
            "NSP へ (XCI → NSP, NSZ → NSP)",
            "nach NSP (XCI → NSP, NSZ → NSP)",
        ],
        "toNsz" => [
            "to NSZ (NSP → NSZ, XCI → NSZ)",
            "a NSZ (NSP → NSZ, XCI → NSZ)",
            "en NSZ (NSP → NSZ, XCI → NSZ)",
            "NSZ へ (NSP → NSZ, XCI → NSZ)",
            "nach NSZ (NSP → NSZ, XCI → NSZ)",
        ],
        "toNup" => [
            "Folder / NX → NUP",
            "Carpeta / NX → NUP",
            "Dossier / NX → NUP",
            "フォルダー / NX → NUP",
            "Ordner / NX → NUP",
        ],
        "toNx" => [
            "NUP / folder → NX",
            "NUP / carpeta → NX",
            "NUP / dossier → NX",
            "NUP / フォルダー → NX",
            "NUP / Ordner → NX",
        ],
        "zstdLevel" => [
            "zstd level",
            "Nivel zstd",
            "Niveau zstd",
            "zstd レベル",
            "zstd-Stufe",
        ],
        "conversion" => [
            "Conversion",
            "Conversión",
            "Conversion",
            "変換設定",
            "Konvertierung",
        ],
        "outputFolder" => [
            "Output folder",
            "Carpeta de salida",
            "Dossier de sortie",
            "出力フォルダー",
            "Ausgabeordner",
        ],
        "convertBtn" => ["Convert", "Convertir", "Convertir", "変換", "Konvertieren"],
        "fwTarget" => [
            "Target firmware",
            "Firmware destino",
            "Firmware cible",
            "対象ファームウェア",
            "Ziel-Firmware",
        ],
        "fwTargetItem" => [
            "{0} or newer (keygen {1})",
            "{0} o superior (keygen {1})",
            "{0} ou plus récent (keygen {1})",
            "{0} 以降 (keygen {1})",
            "{0} oder neuer (Keygen {1})",
        ],
        "fwPatchRsv" => [
            "Also lower RequiredSystemVersion",
            "Bajar también RequiredSystemVersion",
            "Abaisser aussi RequiredSystemVersion",
            "RequiredSystemVersion も下げる",
            "Auch RequiredSystemVersion senken",
        ],
        "fwPatchBtn" => ["Patch", "Parchear", "Patcher", "パッチ", "Patchen"],
        "fwNote" => [
            "Makes games run on older firmware: re-encrypts NCA keys for the chosen key generation, removes titlekey crypto and lowers the minimum system version. Output is an NSP. Needs sigpatches on the console. Games that use newer system features may still crash.",
            "Hace que los juegos corran en firmware más viejo: re-cifra las claves de las NCA para la generación elegida, quita el cifrado por titlekey y baja la versión mínima del sistema. La salida es un NSP. La consola necesita sigpatches. Un juego que use funciones del sistema más nuevas puede cerrarse igual.",
            "Permet de lancer des jeux sur un firmware plus ancien : rechiffre les clés des NCA pour la génération choisie, supprime le chiffrement par titlekey et abaisse la version système minimale. La sortie est un NSP. La console a besoin de sigpatches. Un jeu qui utilise des fonctions système plus récentes peut quand même planter.",
            "古いファームウェアでゲームを動かします: NCA の鍵を選んだ世代で再暗号化し、titlekey 暗号を外し、必要なシステムバージョンを下げます。出力は NSP です。本体に sigpatches が必要です。新しいシステム機能を使うゲームは動かない場合があります。",
            "Lässt Spiele auf älterer Firmware laufen: verschlüsselt die NCA-Schlüssel für die gewählte Generation neu, entfernt die Titlekey-Verschlüsselung und senkt die minimale Systemversion. Ausgabe ist ein NSP. Die Konsole braucht Sigpatches. Spiele, die neuere Systemfunktionen nutzen, können trotzdem abstürzen.",
        ],
        "theme" => ["Theme", "Tema", "Thème", "テーマ", "Design"],
        "themeSystem" => ["System", "Sistema", "Système", "システム", "System"],
        "themeLight" => ["Light", "Claro", "Clair", "ライト", "Hell"],
        "themeDark" => ["Dark", "Oscuro", "Sombre", "ダーク", "Dunkel"],
        "activityLog" => [
            "Activity log",
            "Registro de actividad",
            "Journal d’activité",
            "実行ログ",
            "Aktivitätsprotokoll",
        ],
        "copyLog" => [
            "Copy log",
            "Copiar log",
            "Copier le journal",
            "ログをコピー",
            "Protokoll kopieren",
        ],
        "openFolder" => [
            "Open output folder",
            "Abrir carpeta de salida",
            "Ouvrir le dossier de sortie",
            "出力フォルダーを開く",
            "Ausgabeordner öffnen",
        ],
        "statusReady" => ["Ready", "Listo", "Prêt", "待機中", "Bereit"],
        "statusRunning" => [
            "Working...",
            "Procesando...",
            "Traitement...",
            "処理中...",
            "Wird ausgeführt...",
        ],
        "logEmptyHint" => [
            "Output from extraction, conversion, and firmware patching appears here.",
            "La salida de extracción, conversión y parcheo aparecerá aquí.",
            "La sortie d’extraction, de conversion et de patch s’affiche ici.",
            "展開・変換・ファームウェアパッチのログがここに表示されます。",
            "Ausgaben von Extraktion, Konvertierung und Firmware-Patch erscheinen hier.",
        ],

        // ---------- Messages ----------
        "errProd" => [
            "Select a valid prod.keys file.",
            "Selecciona un prod.keys válido.",
            "Sélectionnez un fichier prod.keys valide.",
            "有効な prod.keys を選択してください。",
            "Wähle eine gültige prod.keys-Datei.",
        ],
        "errTitle" => [
            "The title.keys file does not exist.",
            "El title.keys no existe.",
            "Le fichier title.keys n’existe pas.",
            "title.keys が見つかりません。",
            "Die title.keys-Datei existiert nicht.",
        ],
        "errNoInput" => [
            "Add at least a game, update or DLC.",
            "Añade al menos un juego, update o DLC.",
            "Ajoutez au moins un jeu, une mise à jour ou un DLC.",
            "ゲーム、アップデート、DLC のいずれかを追加してください。",
            "Füge mindestens ein Spiel, Update oder DLC hinzu.",
        ],
        "errMissing" => [
            "One of the input files does not exist.",
            "Algún archivo de entrada no existe.",
            "Un des fichiers d’entrée n’existe pas.",
            "存在しない入力ファイルがあります。",
            "Eine der Eingabedateien existiert nicht.",
        ],
        "errOut" => [
            "Select an output folder.",
            "Selecciona una carpeta de salida.",
            "Sélectionnez un dossier de sortie.",
            "出力フォルダーを選択してください。",
            "Wähle einen Ausgabeordner.",
        ],
        "errNoFiles" => [
            "Add at least one file.",
            "Añade al menos un archivo.",
            "Ajoutez au moins un fichier.",
            "ファイルを 1 つ以上追加してください。",
            "Füge mindestens eine Datei hinzu.",
        ],
        "error" => ["Error", "Error", "Erreur", "エラー", "Fehler"],
        "extractDone" => [
            "Extraction finished. Open the output folder?",
            "Extracción terminada. ¿Abrir la carpeta de salida?",
            "Extraction terminée. Ouvrir le dossier de sortie ?",
            "展開が完了しました。出力フォルダーを開きますか?",
            "Extraktion abgeschlossen. Ausgabeordner öffnen?",
        ],
        "convDoneLog" => [
            "Finished: {0}/{1} converted.",
            "Terminado: {0}/{1} convertidos.",
            "Terminé : {0}/{1} convertis.",
            "完了: {0}/{1} 件変換しました。",
            "Fertig: {0}/{1} konvertiert.",
        ],
        "convDoneMsg" => [
            "{0} of {1} files converted. Open the output folder?",
            "{0} de {1} archivos convertidos. ¿Abrir la carpeta de salida?",
            "{0} fichier(s) sur {1} converti(s). Ouvrir le dossier de sortie ?",
            "{1} 件中 {0} 件を変換しました。出力フォルダーを開きますか?",
            "{0} von {1} Dateien konvertiert. Ausgabeordner öffnen?",
        ],
        "fwDoneLog" => [
            "Finished: {0}/{1} patched.",
            "Terminado: {0}/{1} parcheados.",
            "Terminé : {0}/{1} patchés.",
            "完了: {0}/{1} 件パッチしました。",
            "Fertig: {0}/{1} gepatcht.",
        ],
        "fwDoneMsg" => [
            "{0} of {1} files patched. Open the output folder?",
            "{0} de {1} archivos parcheados. ¿Abrir la carpeta de salida?",
            "{0} fichier(s) sur {1} patché(s). Ouvrir le dossier de sortie ?",
            "{1} 件中 {0} 件をパッチしました。出力フォルダーを開きますか?",
            "{0} von {1} Dateien gepatcht. Ausgabeordner öffnen?",
        ],

        // ---------- Engine logs ----------
        "logOpening" => [
            "Opening [{0}] {1}",
            "Abriendo [{0}] {1}",
            "Ouverture [{0}] {1}",
            "開いています [{0}] {1}",
            "Öffne [{0}] {1}",
        ],
        "kindBase" => ["Base", "Base", "Base", "ベース", "Basis"],
        "kindUpdate" => ["Update", "Update", "Mise à jour", "アップデート", "Update"],
        "kindDlc" => ["DLC", "DLC", "DLC", "DLC", "DLC"],
        "noSecure" => [
            "The XCI has no secure partition.",
            "El XCI no tiene partición segura.",
            "Le XCI n’a pas de partition sécurisée.",
            "XCI にセキュアパーティションがありません。",
            "Das XCI hat keine Secure-Partition.",
        ],
        "logDecompressing" => [
            "  Decompressing {0}...",
            "  Descomprimiendo {0}...",
            "  Décompression de {0}...",
            "  {0} を解凍中...",
            "  Entpacke {0}...",
        ],
        "logNczDone" => [
            "    NCZ decompressed ({0} MiB), re-encrypting sections...",
            "    NCZ descomprimido ({0} MiB), re-cifrando secciones...",
            "    NCZ décompressé ({0} Mio), rechiffrement des sections...",
            "    NCZ を解凍しました ({0} MiB)。セクションを再暗号化中...",
            "    NCZ entpackt ({0} MiB), Abschnitte werden neu verschlüsselt...",
        ],
        "badNcz" => [
            "Invalid NCZ: NCZSECTN header missing",
            "NCZ inválido: falta NCZSECTN",
            "NCZ invalide : en-tête NCZSECTN manquant",
            "無効な NCZ: NCZSECTN ヘッダーがありません",
            "Ungültiges NCZ: NCZSECTN-Header fehlt",
        ],
        "logGame" => [
            "Game {0}",
            "Juego {0}",
            "Jeu {0}",
            "ゲーム {0}",
            "Spiel {0}",
        ],
        "logPlusUpdate" => [
            " + update",
            " + update",
            " + mise à jour",
            " + アップデート",
            " + Update",
        ],
        "logExtracting" => [
            "  Extracting {0} -> {1}",
            "  Extrayendo {0} -> {1}",
            "  Extraction de {0} -> {1}",
            "  {0} を展開中 -> {1}",
            "  Extrahiere {0} -> {1}",
        ],
        "romfsWithUpdate" => [
            "RomFS (update applied)",
            "RomFS (con update aplicado)",
            "RomFS (mise à jour appliquée)",
            "RomFS (アップデート適用済み)",
            "RomFS (Update angewendet)",
        ],
        "updateNoBase" => [
            "[!] Update {0} without base game: only ExeFS is extracted (RomFS needs the base game).",
            "[!] Update {0} sin juego base: sólo se extrae ExeFS (el RomFS necesita el base).",
            "[!] Mise à jour {0} sans jeu de base : seul l’ExeFS est extrait (le RomFS nécessite le jeu de base).",
            "[!] アップデート {0} にベースゲームがありません: ExeFS のみ展開します (RomFS にはベースゲームが必要です)。",
            "[!] Update {0} ohne Basisspiel: nur ExeFS wird extrahiert (RomFS benötigt das Basisspiel).",
        ],
        "noSection" => [
            "  [!] {0}: the NCA has no such section.",
            "  [!] {0}: la NCA no tiene esa sección.",
            "  [!] {0} : la NCA ne contient pas cette section.",
            "  [!] {0}: NCA にこのセクションがありません。",
            "  [!] {0}: Die NCA hat diesen Abschnitt nicht.",
        ],
        "infoName" => ["Name", "Nombre", "Nom", "名前", "Name"],
        "infoVersion" => ["Version", "Versión", "Version", "バージョン", "Version"],
        "logDone" => ["Done.", "Listo.", "Terminé.", "完了。", "Fertig."],
        "logCompressing" => [
            "  Compressing {0} (level {1})",
            "  Comprimiendo {0} (nivel {1})",
            "  Compression de {0} (niveau {1})",
            "  {0} を圧縮中 (レベル {1})",
            "  Komprimiere {0} (Stufe {1})",
        ],
        "logCopying" => [
            "  Copying {0}",
            "  Copiando {0}",
            "  Copie de {0}",
            "  {0} をコピー中",
            "  Kopiere {0}",
        ],
        "tooManyFiles" => [
            "Too many files for the PFS0 header.",
            "Demasiados archivos para la cabecera PFS0.",
            "Trop de fichiers pour l’en-tête PFS0.",
            "PFS0 ヘッダーに対してファイルが多すぎます。",
            "Zu viele Dateien für den PFS0-Header.",
        ],
        "badNup" => [
            "Not a valid NUP package.",
            "No es un paquete NUP válido.",
            "Ce n’est pas un paquet NUP valide.",
            "有効な NUP パッケージではありません。",
            "Kein gültiges NUP-Paket.",
        ],
        "logNupTitle" => [
            "  Title {0}: {1} v{2}",
            "  Título {0}: {1} v{2}",
            "  Titre {0} : {1} v{2}",
            "  タイトル {0}: {1} v{2}",
            "  Titel {0}: {1} v{2}",
        ],
        "logNupExtracting" => [
            "Game {0} v{1} (Switch 2, already decrypted)",
            "Juego {0} v{1} (Switch 2, ya descifrado)",
            "Jeu {0} v{1} (Switch 2, déjà déchiffré)",
            "ゲーム {0} v{1} (Switch 2、復号済み)",
            "Spiel {0} v{1} (Switch 2, bereits entschlüsselt)",
        ],
        "nupBadFrame" => [
            "{0}: decompressed to {1} bytes, {2} expected",
            "{0}: se descomprimió a {1} bytes, se esperaban {2}",
            "{0} : décompressé en {1} octets, {2} attendus",
            "{0}: 解凍後 {1} バイト ({2} バイトのはず)",
            "{0}: auf {1} Bytes entpackt, {2} erwartet",
        ],
        "unsafePath" => [
            "Unsafe path in the package: {0}",
            "Ruta no segura en el paquete: {0}",
            "Chemin dangereux dans le paquet : {0}",
            "パッケージ内に安全でないパスがあります: {0}",
            "Unsichere Pfadangabe im Paket: {0}",
        ],
        "nupNoConvert" => [
            "{0}: NUP files (Switch 2) can only be extracted, not converted.",
            "{0}: los NUP (Switch 2) sólo se pueden extraer, no convertir.",
            "{0} : les NUP (Switch 2) peuvent seulement être extraits, pas convertis.",
            "{0}: NUP (Switch 2) は展開のみ可能で、変換はできません。",
            "{0}: NUP-Dateien (Switch 2) können nur extrahiert, nicht konvertiert werden.",
        ],
        "badNpdm" => [
            "Invalid main.npdm: {0}",
            "main.npdm no válido: {0}",
            "main.npdm invalide : {0}",
            "無効な main.npdm: {0}",
            "Ungültige main.npdm: {0}",
        ],
        "nupNoGame" => [
            "{0}: no exefs/ or romfs/ folder found (or base/ and updates/<version>/).",
            "{0}: no hay carpetas exefs/ ni romfs/ (ni base/ y updates/<versión>/).",
            "{0} : aucun dossier exefs/ ou romfs/ (ni base/ et updates/<version>/).",
            "{0}: exefs/ や romfs/ (または base/ と updates/<バージョン>/) が見つかりません。",
            "{0}: kein exefs/- oder romfs/-Ordner gefunden (oder base/ und updates/<Version>/).",
        ],
        "nupNoNpdm" => [
            "{0}: exefs/main.npdm is missing, so the title ID is unknown.",
            "{0}: falta exefs/main.npdm, no se puede saber el Title ID.",
            "{0} : exefs/main.npdm manquant, impossible de connaître le Title ID.",
            "{0}: exefs/main.npdm がないため Title ID がわかりません。",
            "{0}: exefs/main.npdm fehlt, daher ist die Title-ID unbekannt.",
        ],
        "logNupPacking" => [
            "  Packing {0} title(s), {1} files ({2} MiB)",
            "  Empaquetando {0} título(s), {1} archivos ({2} MiB)",
            "  Empaquetage de {0} titre(s), {1} fichiers ({2} Mio)",
            "  {0} タイトル、{1} ファイル ({2} MiB) をパック中",
            "  Packe {0} Titel, {1} Dateien ({2} MiB)",
        ],
        "logNupPkg" => [
            "  {0} {1} v{2}: exefs={3} romfs={4}",
            "  {0} {1} v{2}: exefs={3} romfs={4}",
            "  {0} {1} v{2} : exefs={3} romfs={4}",
            "  {0} {1} v{2}: exefs={3} romfs={4}",
            "  {0} {1} v{2}: exefs={3} romfs={4}",
        ],
        "nupReadChanged" => [
            "{0} changed while it was being read.",
            "{0} cambió mientras se leía.",
            "{0} a changé pendant la lecture.",
            "{0} が読み込み中に変更されました。",
            "{0} hat sich beim Lesen geändert.",
        ],
        "errNotFolder" => [
            "For Folder / NX → NUP, add extracted game folders (with exefs/ and romfs/) or .nx files.",
            "Para Carpeta / NX → NUP añade carpetas de juegos extraídos (con exefs/ y romfs/) o archivos .nx.",
            "Pour Dossier / NX → NUP, ajoutez des dossiers de jeux extraits (avec exefs/ et romfs/) ou des fichiers .nx.",
            "フォルダー / NX → NUP では、展開済みゲームのフォルダー (exefs/ と romfs/ を含む) か .nx ファイルを追加してください。",
            "Für Ordner / NX → NUP bitte entpackte Spielordner (mit exefs/ und romfs/) oder .nx-Dateien hinzufügen.",
        ],
        "kindBaseNup" => ["Base", "Base", "Base", "ベース", "Basis"],
        "kindUpdateNup" => ["Update", "Update", "Mise à jour", "アップデート", "Update"],
        "fwMissingKeys" => [
            "Your prod.keys has no keys for key generation {0}.",
            "Tu prod.keys no tiene claves para la generación {0}.",
            "Votre prod.keys n’a pas de clés pour la génération {0}.",
            "prod.keys に世代 {0} の鍵がありません。",
            "Deine prod.keys enthält keine Schlüssel für Generation {0}.",
        ],
        "fwSkipNca" => [
            "  {0}: not an NCA3, copied unchanged",
            "  {0}: no es NCA3, se copia sin cambios",
            "  {0} : pas un NCA3, copié tel quel",
            "  {0}: NCA3 ではないため、そのままコピーします",
            "  {0}: kein NCA3, unverändert kopiert",
        ],
        "fwNoTitleKey" => [
            "{0}: needs a ticket/titlekey that was not found.",
            "{0}: necesita un ticket/titlekey que no se encontró.",
            "{0} : nécessite un ticket/titlekey introuvable.",
            "{0}: 必要なチケット/titlekey が見つかりません。",
            "{0}: benötigt ein Ticket/einen Titlekey, der nicht gefunden wurde.",
        ],
        "fwLogNca" => [
            "  {0}: keygen {1} → {2}{3}",
            "  {0}: keygen {1} → {2}{3}",
            "  {0} : keygen {1} → {2}{3}",
            "  {0}: keygen {1} → {2}{3}",
            "  {0}: Keygen {1} → {2}{3}",
        ],
        "fwRightsRemoved" => [
            " (titlekey → standard crypto)",
            " (titlekey → cifrado estándar)",
            " (titlekey → chiffrement standard)",
            " (titlekey → 標準暗号)",
            " (Titlekey → Standardverschlüsselung)",
        ],
        "fwBadMeta" => [
            "Unsupported Meta NCA layout.",
            "Formato de Meta NCA no soportado.",
            "Format de NCA Meta non pris en charge.",
            "未対応の Meta NCA 形式です。",
            "Nicht unterstütztes Meta-NCA-Format.",
        ],
        "fwLogRsv" => [
            "  RequiredSystemVersion {0} → {1}",
            "  RequiredSystemVersion {0} → {1}",
            "  RequiredSystemVersion {0} → {1}",
            "  RequiredSystemVersion {0} → {1}",
            "  RequiredSystemVersion {0} → {1}",
        ],
        "nxOnlyDecrypted" => [
            "{0}: NX can only be made from a NUP or an extracted game folder (NSP/XCI/NSZ are encrypted).",
            "{0}: el NX solo se puede crear desde un NUP o una carpeta de juego extraído (NSP/XCI/NSZ van cifrados).",
            "{0} : un NX ne peut être créé qu’à partir d’un NUP ou d’un dossier de jeu extrait (NSP/XCI/NSZ sont chiffrés).",
            "{0}: NX は NUP か展開済みゲームフォルダーからのみ作成できます (NSP/XCI/NSZ は暗号化されています)。",
            "{0}: NX kann nur aus einem NUP oder einem entpackten Spielordner erstellt werden (NSP/XCI/NSZ sind verschlüsselt).",
        ],
        "nxLibMissingLinux" => [
            "libnxformat.so was not found. Place libnxformat.so next to the executable, in {0}, or install it in your library path (build from https://github.com/fab918/nxformat).",
            "No se encontró libnxformat.so. Coloca libnxformat.so junto al ejecutable, en {0}, o instálalo en la ruta de librerías (compila desde https://github.com/fab918/nxformat).",
            "libnxformat.so introuvable. Placez libnxformat.so près de l’exécutable, dans {0}, ou dans le chemin des bibliothèques (https://github.com/fab918/nxformat).",
            "libnxformat.so が見つかりません。実行ファイルと同じ場所、{0}、またはライブラリ検索パスに配置してください (https://github.com/fab918/nxformat)。",
            "libnxformat.so wurde nicht gefunden. Lege libnxformat.so neben die ausführbare Datei, in {0} oder in den Bibliothekspfad (https://github.com/fab918/nxformat).",
        ],
        "errOutInsideInput" => [
            "The output folder cannot be inside the game folder being packed.",
            "La carpeta de salida no puede estar dentro de la carpeta del juego que se empaqueta.",
            "Le dossier de sortie ne peut pas se trouver dans le dossier du jeu à empaqueter.",
            "出力フォルダーを、パックするゲームフォルダーの中にすることはできません。",
            "Der Ausgabeordner darf nicht im zu packenden Spielordner liegen.",
        ],
        "errDiskSpace" => [
            "Not enough free space on {0}: about {1} GB needed, {2} GB free. Choose another output folder or free up space.",
            "Espacio insuficiente en {0}: se necesitan unos {1} GB y hay {2} GB libres. Elige otra carpeta de salida o libera espacio.",
            "Espace insuffisant sur {0} : environ {1} Go requis, {2} Go libres. Choisissez un autre dossier de sortie ou libérez de l’espace.",
            "{0} の空き容量が不足しています: 約 {1} GB 必要、空き {2} GB。別の出力フォルダーを選ぶか、空き容量を確保してください。",
            "Nicht genug Speicherplatz auf {0}: etwa {1} GB benötigt, {2} GB frei. Wähle einen anderen Ausgabeordner oder schaffe Platz.",
        ],
        "logNxVerify" => [
            "  Verifying NX...",
            "  Verificando NX...",
            "  Vérification du NX...",
            "  NX を検証中...",
            "  NX wird geprüft...",
        ],
        "errNxInputs" => [
            "For → NX, add .nup files or extracted game folders.",
            "Para → NX añade archivos .nup o carpetas de juegos extraídos.",
            "Pour → NX, ajoutez des fichiers .nup ou des dossiers de jeux extraits.",
            "→ NX では .nup ファイルか展開済みゲームフォルダーを追加してください。",
            "Für → NX bitte .nup-Dateien oder entpackte Spielordner hinzufügen.",
        ],
        "converted" => [
            "converted",
            "convertido",
            "converti",
            "変換済み",
            "konvertiert",
        ],
        _ => return None,
    };
    Some(row)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_placeholders_in_all_languages() {
        for lang in Language::ALL {
            let formatted = lang.fmt("convDoneLog", &["3", "5"]);
            assert!(formatted.contains('3') && formatted.contains('5'));
            assert!(!formatted.contains("{0}"));
        }
    }
}
