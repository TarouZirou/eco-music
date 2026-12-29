package dev.sapi.ecomusic;

import java.util.Locale;

/**
 * 9-language localization (JA / EN / ZH-Hans / ZH-Hant / KO / ES / RU / DE / FR).
 * Zero external resources or runtime allocations needed.
 */
public final class I18n {
    public enum Lang {
        JA("JA", "日本語"),
        EN("EN", "English"),
        ZH_HANS("简中", "简体中文"),
        ZH_HANT("繁中", "繁體中文"),
        KO("KO", "한국어"),
        ES("ES", "Español"),
        RU("RU", "Русский"),
        DE("DE", "Deutsch"),
        FR("FR", "Français");

        public final String shortCode;
        public final String nativeName;

        Lang(String shortCode, String nativeName) {
            this.shortCode = shortCode;
            this.nativeName = nativeName;
        }

        public static Lang detectSystem() {
            return fromLocale(Locale.getDefault());
        }

        public static Lang fromLocale(Locale locale) {
            if (locale == null) return EN;
            String tag = locale.toLanguageTag().toLowerCase(Locale.ROOT);
            return fromTag(tag);
        }

        public static Lang fromTag(String raw) {
            if (raw == null) return EN;
            String lower = raw.trim().toLowerCase(Locale.ROOT).replace('_', '-');
            if (lower.startsWith("ja")) return JA;
            if (lower.startsWith("zh-tw") || lower.startsWith("zh-hk")
                || lower.startsWith("zh-mo") || lower.startsWith("zh-hant")) return ZH_HANT;
            if (lower.startsWith("zh")) return ZH_HANS;
            if (lower.startsWith("ko")) return KO;
            if (lower.startsWith("es")) return ES;
            if (lower.startsWith("ru")) return RU;
            if (lower.startsWith("de")) return DE;
            if (lower.startsWith("fr")) return FR;
            return EN;
        }

        public static Lang fromCode(String code) {
            if (code == null) return null;
            for (Lang l : values()) {
                if (l.name().equalsIgnoreCase(code)) return l;
            }
            return null;
        }
    }

    public static final class Strings {
        public final String tracksSuffix;
        public final String selectBookmark;
        public final String urlHint;
        public final String btnLoad;
        public final String btnLocal;
        public final String btnSave;
        public final String btnRemove;
        public final String searchHint;
        public final String nowPlaceholder;
        public final String statusReady;
        public final String statusLoading;
        public final String statusLoadingMore;
        public final String statusFetchingAudio;
        public final String statusPlaying;
        public final String statusBuffering;
        public final String statusPaused;
        public final String statusStopped;
        public final String statusErrorRetry;
        public final String statusErrorStopped;
        public final String statusSaved;
        public final String statusRemoved;
        public final String emptyTracksHint;
        public final String emptySearchHint;
        public final String errLoadFirst;
        public final String errMaxBookmarks;
        public final String errInvalidInput;
        public final String errLoadFailed;
        public final String errService;
        public final String errNoSharedLink;
        public final String localDialogTitle;
        public final String localPickFile;
        public final String localPickFolder;
        public final String cdPlay;
        public final String cdPrev;
        public final String cdPlayPause;
        public final String cdNext;
        public final String cdStop;
        public final String cdShuffleOn;
        public final String cdShuffleOff;
        public final String cdRepeatOff;
        public final String cdRepeatAll;
        public final String cdRepeatOne;
        public final String cdRepeatAb;
        public final String cdMute;
        public final String cdVolume;
        public final String cdSeek;
        public final String cdCaseSensitive;
        public final String cdClearSearch;
        public final String cdSetA;
        public final String cdSetB;
        public final String cdClearAb;
        public final String cdLanguage;

        Strings(
            String tracksSuffix, String selectBookmark, String urlHint,
            String btnLoad, String btnLocal, String btnSave, String btnRemove,
            String searchHint, String nowPlaceholder,
            String statusReady, String statusLoading, String statusLoadingMore,
            String statusFetchingAudio, String statusPlaying, String statusBuffering,
            String statusPaused, String statusStopped, String statusErrorRetry,
            String statusErrorStopped, String statusSaved, String statusRemoved,
            String emptyTracksHint, String emptySearchHint,
            String errLoadFirst, String errMaxBookmarks, String errInvalidInput,
            String errLoadFailed, String errService, String errNoSharedLink,
            String localDialogTitle, String localPickFile, String localPickFolder,
            String cdPlay, String cdPrev, String cdPlayPause, String cdNext, String cdStop,
            String cdShuffleOn, String cdShuffleOff,
            String cdRepeatOff, String cdRepeatAll, String cdRepeatOne, String cdRepeatAb,
            String cdMute, String cdVolume, String cdSeek,
            String cdCaseSensitive, String cdClearSearch,
            String cdSetA, String cdSetB, String cdClearAb, String cdLanguage
        ) {
            this.tracksSuffix = tracksSuffix;
            this.selectBookmark = selectBookmark;
            this.urlHint = urlHint;
            this.btnLoad = btnLoad;
            this.btnLocal = btnLocal;
            this.btnSave = btnSave;
            this.btnRemove = btnRemove;
            this.searchHint = searchHint;
            this.nowPlaceholder = nowPlaceholder;
            this.statusReady = statusReady;
            this.statusLoading = statusLoading;
            this.statusLoadingMore = statusLoadingMore;
            this.statusFetchingAudio = statusFetchingAudio;
            this.statusPlaying = statusPlaying;
            this.statusBuffering = statusBuffering;
            this.statusPaused = statusPaused;
            this.statusStopped = statusStopped;
            this.statusErrorRetry = statusErrorRetry;
            this.statusErrorStopped = statusErrorStopped;
            this.statusSaved = statusSaved;
            this.statusRemoved = statusRemoved;
            this.emptyTracksHint = emptyTracksHint;
            this.emptySearchHint = emptySearchHint;
            this.errLoadFirst = errLoadFirst;
            this.errMaxBookmarks = errMaxBookmarks;
            this.errInvalidInput = errInvalidInput;
            this.errLoadFailed = errLoadFailed;
            this.errService = errService;
            this.errNoSharedLink = errNoSharedLink;
            this.localDialogTitle = localDialogTitle;
            this.localPickFile = localPickFile;
            this.localPickFolder = localPickFolder;
            this.cdPlay = cdPlay;
            this.cdPrev = cdPrev;
            this.cdPlayPause = cdPlayPause;
            this.cdNext = cdNext;
            this.cdStop = cdStop;
            this.cdShuffleOn = cdShuffleOn;
            this.cdShuffleOff = cdShuffleOff;
            this.cdRepeatOff = cdRepeatOff;
            this.cdRepeatAll = cdRepeatAll;
            this.cdRepeatOne = cdRepeatOne;
            this.cdRepeatAb = cdRepeatAb;
            this.cdMute = cdMute;
            this.cdVolume = cdVolume;
            this.cdSeek = cdSeek;
            this.cdCaseSensitive = cdCaseSensitive;
            this.cdClearSearch = cdClearSearch;
            this.cdSetA = cdSetA;
            this.cdSetB = cdSetB;
            this.cdClearAb = cdClearAb;
            this.cdLanguage = cdLanguage;
        }
    }

    private static final Strings JA = new Strings(
        "曲", "登録済みリストを選択",
        "URL / ローカル または論理式 (A) | (B), (A) & (B)",
        "取得", "ローカル", "登録", "削除",
        "曲名検索 (PCRE 正規表現)", "未再生",
        "リンクを貼り付けるか「取得」を押してください", "読み込み中…", "次の100件を読み込み中…",
        "音声取得中…", "再生中 · 省メモリ / 次曲先読み", "バッファ補充中…",
        "一時停止", "停止中", "再接続を試行中…",
        "再接続に失敗して停止しました", "再生リストを登録しました", "登録済みリストを削除しました",
        "音楽リンクを貼り付けるか「ローカル」から音源を選択してください", "一致する曲がありません",
        "先にこのリスト・音源を取得してください", "登録は最大200件です",
        "有効な音楽URL（YouTube / Spotify / Apple Music / SoundCloud / Bandcamp 等）または論理式を入力してください",
        "取得失敗。公開設定・通信を確認してください。", "再生サービスへ接続できません",
        "共有内容に対応する音楽リンクがありません",
        "ローカル音源を選択", "音声ファイル", "フォルダ",
        "最初から再生", "前の曲", "再生 / 一時停止", "次の曲", "停止",
        "シャッフル: オン", "シャッフル: オフ",
        "リピート: なし", "リピート: 全曲", "リピート: 1曲", "リピート: A-B区間",
        "ミュート切替", "音量", "再生位置シークバー",
        "大文字・小文字を区別", "検索をクリア",
        "始点Aを設定", "終点Bを設定", "A-B区間を解除", "表示言語"
    );

    private static final Strings EN = new Strings(
        " tracks", "Saved playlists",
        "URL / local or set expr: (A) | (B), (A) & (B)",
        "Load", "Local", "Save", "Delete",
        "Search tracks (PCRE regex)", "Not playing",
        "Paste a music link or press Load", "Loading…", "Loading next 100 tracks…",
        "Loading audio…", "Playing · Low RAM / Next Preloaded", "Buffering…",
        "Paused", "Stopped", "Reconnecting…",
        "Reconnect failed; stopped", "Playlist saved", "Saved playlist removed",
        "Paste a music link above or tap Local to pick audio files", "No matching tracks",
        "Load this source before saving", "Maximum 200 bookmarks",
        "Enter a valid music URL (YouTube / Spotify / Apple Music / SoundCloud / Bandcamp) or set expression.",
        "Failed to load source. Check visibility or network.", "Cannot connect to playback service",
        "No supported music link in shared text",
        "Open local audio", "Audio file", "Folder",
        "Play queue", "Previous track", "Play or pause", "Next track", "Stop",
        "Shuffle on", "Shuffle off",
        "Repeat off", "Repeat all", "Repeat one", "A-B loop repeat",
        "Toggle mute", "Volume", "Seek bar",
        "Match case", "Clear search",
        "Set loop start A", "Set loop end B", "Clear A-B loop", "Language"
    );

    private static final Strings ZH_HANS = new Strings(
        " 首", "已保存播放列表",
        "链接 / 本地 或集合式 (A) | (B), (A) & (B)",
        "获取", "本地", "收藏", "删除",
        "搜索曲目 (PCRE 正则表达式)", "未播放",
        "粘贴音乐链接或点击获取", "正在加载…", "正在加载接下来 100 首…",
        "正在获取音频…", "播放中 · 省内存 / 下一首已预载", "缓冲中…",
        "已暂停", "已停止", "正在重试连接…",
        "重连失败，已停止", "已收藏播放列表", "已删除收藏列表",
        "在上方粘贴音乐链接或点击“本地”选择音频文件", "没有匹配的曲目",
        "请先获取此列表或音频源", "最多保存 200 项",
        "请输入有效的音乐链接（YouTube / Spotify / Apple Music / SoundCloud / Bandcamp 等）或集合式。",
        "加载失败，请检查网络或公开权限。", "无法连接到播放服务",
        "分享内容中没有受支持的音乐链接",
        "选择本地音频", "音频文件", "文件夹",
        "播放队列", "上一首", "播放或暂停", "下一首", "停止",
        "随机播放: 开", "随机播放: 关",
        "不循环", "列表循环", "单曲循环", "A-B 区间循环",
        "静音切换", "音量", "播放进度条",
        "区分大小写", "清除搜索",
        "设置起点 A", "设置终点 B", "清除 A-B 区间", "语言"
    );

    private static final Strings ZH_HANT = new Strings(
        " 首", "已儲存播放清單",
        "連結 / 本機 或集合式 (A) | (B), (A) & (B)",
        "取得", "本機", "收藏", "刪除",
        "搜尋曲目 (PCRE 正規表示式)", "未播放",
        "貼上音樂連結或點擊取得", "載入中…", "正在載入接下來 100 首…",
        "正在取得音訊…", "播放中 · 省記憶體 / 下一首已預載", "緩衝中…",
        "已暫停", "已停止", "正在重新連線…",
        "重連失敗，已停止", "已儲存播放清單", "已刪除儲存的清單",
        "在上方貼上音樂連結或點擊「本機」選擇音訊檔案", "沒有相符的曲目",
        "請先取得此清單或音訊來源", "最多儲存 200 筆",
        "請輸入有效的音樂連結（YouTube / Spotify / Apple Music / SoundCloud / Bandcamp 等）或集合式。",
        "載入失敗，請檢查網路或公開設定。", "無法連線至播放服務",
        "分享內容中沒有支援的音樂連結",
        "選擇本機音訊", "音訊檔案", "資料夾",
        "播放佇列", "上一首", "播放或暫停", "下一首", "停止",
        "隨機播放: 開", "隨機播放: 關",
        "不重複", "全部重複", "單曲重複", "A-B 區間重複",
        "靜音切換", "音量", "播放進度列",
        "區分大小寫", "清除搜尋",
        "設定起點 A", "設定終點 B", "清除 A-B 區間", "語言"
    );

    private static final Strings KO = new Strings(
        "곡", "저장된 재생목록",
        "URL / 로컬 또는 집합식 (A) | (B), (A) & (B)",
        "불러오기", "로컬", "저장", "삭제",
        "트랙 검색 (PCRE 정규식)", "재생 안 함",
        "음악 링크를 붙여넣거나 불러오기를 누르세요", "불러오는 중…", "다음 100곡 불러오는 중…",
        "오디오 가져오는 중…", "재생 중 · 저메모리 / 다음 곡 미리 로드됨", "버퍼링 중…",
        "일시정지", "정지됨", "재연결 시도 중…",
        "재연결 실패로 정지되었습니다", "재생목록을 저장했습니다", "저장된 목록을 삭제했습니다",
        "음악 링크를 붙여넣거나 '로컬'을 눌러 오디오를 선택하세요", "일치하는 트랙이 없습니다",
        "먼저 이 목록 또는 음원을 불러오세요", "최대 200개까지 저장할 수 있습니다",
        "유효한 음악 URL(YouTube / Spotify / Apple Music / SoundCloud / Bandcamp 등) 또는 집합식을 입력하세요.",
        "불러오기 실패. 공개 설정 및 네트워크를 확인하세요.", "재생 서비스에 연결할 수 없습니다",
        "공유 텍스트에 지원되는 음악 링크가 없습니다",
        "로컬 오디오 선택", "오디오 파일", "폴더",
        "재생", "이전 곡", "재생 / 일시정지", "다음 곡", "정지",
        "셔플 켜짐", "셔플 꺼짐",
        "반복 없음", "전체 반복", "한 곡 반복", "A-B 구간 반복",
        "음소거 전환", "볼륨", "재생 위치 막대",
        "대소문자 구분", "검색 지우기",
        "시작점 A 설정", "종료점 B 설정", "A-B 구간 해제", "언어"
    );

    private static final Strings ES = new Strings(
        " pistas", "Listas guardadas",
        "URL / local o expresión (A) | (B), (A) & (B)",
        "Cargar", "Local", "Guardar", "Eliminar",
        "Buscar pistas (regex PCRE)", "Sin reproducción",
        "Pega un enlace de música o pulsa Cargar", "Cargando…", "Cargando siguientes 100 pistas…",
        "Obteniendo audio…", "Reproduciendo · Bajo RAM / Precargado", "Almacenando en búfer…",
        "En pausa", "Detenido", "Reconectando…",
        "Error al reconectar; detenido", "Lista guardada", "Lista eliminada",
        "Pega un enlace musical arriba o pulsa Local para elegir audio", "Sin pistas coincidentes",
        "Carga esta fuente antes de guardar", "Máximo 200 marcadores",
        "Introduce una URL de música válida (YouTube / Spotify / Apple Music / SoundCloud / Bandcamp) o expresión.",
        "Error al cargar. Revisa la red o visibilidad.", "No se pudo conectar al servicio de audio",
        "No hay enlace musical compatible en el texto compartido",
        "Abrir audio local", "Archivo de audio", "Carpeta",
        "Reproducir", "Pista anterior", "Reproducir o pausar", "Pista siguiente", "Detener",
        "Aleatorio activado", "Aleatorio desactivado",
        "Sin repetición", "Repetir todo", "Repetir una pista", "Repetición A-B",
        "Silenciar", "Volumen", "Barra de búsqueda",
        "Distinguir mayúsculas", "Limpiar búsqueda",
        "Fijar inicio A", "Fijar fin B", "Borrar bucle A-B", "Idioma"
    );

    private static final Strings RU = new Strings(
        " трек.", "Сохранённые плейлисты",
        "URL / файл или выражение (A) | (B), (A) & (B)",
        "Загрузить", "Файл", "Сохранить", "Удалить",
        "Поиск треков (PCRE regex)", "Не воспроизводится",
        "Вставьте ссылку на музыку или нажмите Загрузить", "Загрузка…", "Загрузка следующих 100 треков…",
        "Получение аудио…", "Воспроизведение · Мало RAM / Предзагрузка", "Буферизация…",
        "Пауза", "Остановлено", "Повторное подключение…",
        "Не удалось подключиться; остановлено", "Плейлист сохранён", "Плейлист удалён",
        "Вставьте ссылку выше или нажмите «Файл» для выбора аудио", "Совпадений не найдено",
        "Сначала загрузите этот источник", "Максимум 200 закладок",
        "Введите корректную ссылку (YouTube / Spotify / Apple Music / SoundCloud / Bandcamp) или выражение.",
        "Ошибка загрузки. Проверьте сеть и доступность.", "Нет связи со службой воспроизведения",
        "В тексте нет поддерживаемой ссылки",
        "Открыть локальное аудио", "Аудиофайл", "Папка",
        "Воспроизвести", "Предыдущий трек", "Воспроизведение или пауза", "Следующий трек", "Стоп",
        "Перемешивание вкл", "Перемешивание выкл",
        "Без повтора", "Повтор списка", "Повтор трека", "Повтор A-B",
        "Выключить звук", "Громкость", "Полоса перемотки",
        "Учитывать регистр", "Очистить поиск",
        "Установить начало A", "Установить конец B", "Сбросить A-B", "Язык"
    );

    private static final Strings DE = new Strings(
        " Titel", "Gespeicherte Listen",
        "URL / lokal oder Ausdruck (A) | (B), (A) & (B)",
        "Laden", "Lokal", "Speichern", "Löschen",
        "Titel suchen (PCRE-Regex)", "Keine Wiedergabe",
        "Musik-Link einfügen oder Laden drücken", "Wird geladen…", "Lade nächste 100 Titel…",
        "Audio wird geladen…", "Wiedergabe · Wenig RAM / Vorgeladen", "Puffern…",
        "Pausiert", "Gestoppt", "Verbindung wird wiederhergestellt…",
        "Verbindung fehlgeschlagen; gestoppt", "Liste gespeichert", "Liste gelöscht",
        "Musik-Link oben einfügen oder Lokal tippen", "Keine passenden Titel",
        "Quelle vor dem Speichern zuerst laden", "Maximal 200 Lesezeichen",
        "Gültige Musik-URL (YouTube / Spotify / Apple Music / SoundCloud / Bandcamp) oder Ausdruck eingeben.",
        "Laden fehlgeschlagen. Netzwerk und Sichtbarkeit prüfen.", "Keine Verbindung zum Wiedergabedienst",
        "Kein unterstützter Musik-Link im geteilten Text",
        "Lokales Audio öffnen", "Audiodatei", "Ordner",
        "Abspielen", "Vorheriger Titel", "Abspielen oder Pause", "Nächster Titel", "Stopp",
        "Zufallswiedergabe ein", "Zufallswiedergabe aus",
        "Keine Wiederholung", "Alle wiederholen", "Einen Titel wiederholen", "A-B-Schleife",
        "Stummschalten", "Lautstärke", "Fortschrittsbalken",
        "Groß-/Kleinschreibung", "Suche leeren",
        "Startpunkt A setzen", "Endpunkt B setzen", "A-B-Schleife löschen", "Sprache"
    );

    private static final Strings FR = new Strings(
        " pistes", "Listes enregistrées",
        "URL / local ou expression (A) | (B), (A) & (B)",
        "Charger", "Local", "Enregistrer", "Supprimer",
        "Rechercher des pistes (regex PCRE)", "Aucune lecture",
        "Collez un lien musical ou appuyez sur Charger", "Chargement…", "Chargement des 100 pistes suivantes…",
        "Chargement audio…", "Lecture · Faible RAM / Préchargé", "Mise en mémoire tampon…",
        "En pause", "Arrêté", "Reconnexion…",
        "Échec de reconnexion ; arrêté", "Liste enregistrée", "Liste supprimée",
        "Collez un lien musical ci-dessus ou touchez Local", "Aucune piste correspondante",
        "Chargez d'abord cette source avant d'enregistrer", "Maximum 200 favoris",
        "Saisissez une URL musicale valide (YouTube / Spotify / Apple Music / SoundCloud / Bandcamp) ou expression.",
        "Échec du chargement. Vérifiez le réseau ou la visibilité.", "Impossible de joindre le service audio",
        "Aucun lien musical pris en charge dans le partage",
        "Ouvrir un audio local", "Fichier audio", "Dossier",
        "Lire", "Piste précédente", "Lecture ou pause", "Piste suivante", "Arrêter",
        "Aléatoire activé", "Aléatoire désactivé",
        "Pas de répétition", "Tout répéter", "Répéter une piste", "Boucle A-B",
        "Muet", "Volume", "Barre de progression",
        "Respecter la casse", "Effacer la recherche",
        "Définir début A", "Définir fin B", "Effacer boucle A-B", "Langue"
    );

    public static Strings of(Lang lang) {
        if (lang == null) return EN;
        switch (lang) {
            case JA: return JA;
            case ZH_HANS: return ZH_HANS;
            case ZH_HANT: return ZH_HANT;
            case KO: return KO;
            case ES: return ES;
            case RU: return RU;
            case DE: return DE;
            case FR: return FR;
            default: return EN;
        }
    }
}
