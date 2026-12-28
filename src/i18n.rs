//! 多言語ローカライズ（日本語・英語・簡体字・繁体字・韓国語・スペイン語・ロシア語・ドイツ語・フランス語）。
//! すべてコンパイル時 `&'static str` テーブルで保持するため追加ヒープ確保は 0 バイト。

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lang {
	Ja,
	En,
	ZhHans,
	ZhHant,
	Ko,
	Es,
	Ru,
	De,
	Fr,
}

impl Lang {
	pub const ALL: [Lang; 9] = [
		Lang::Ja,
		Lang::En,
		Lang::ZhHans,
		Lang::ZhHant,
		Lang::Ko,
		Lang::Es,
		Lang::Ru,
		Lang::De,
		Lang::Fr,
	];

	/// 環境変数 (`LC_ALL`, `LC_MESSAGES`, `LANG`) から初期言語を自動判定する。
	pub fn detect_system() -> Self {
		for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
			if let Ok(val) = std::env::var(var)
				&& !val.trim().is_empty()
				&& val != "C"
				&& val != "POSIX"
			{
				return Self::from_locale(&val);
			}
		}
		Self::En
	}

	pub fn from_locale(locale: &str) -> Self {
		let lower = locale.trim().to_ascii_lowercase();
		if lower.starts_with("ja") {
			Self::Ja
		} else if lower.starts_with("zh_tw")
			|| lower.starts_with("zh-tw")
			|| lower.starts_with("zh_hk")
			|| lower.starts_with("zh-hk")
			|| lower.starts_with("zh_mo")
			|| lower.starts_with("zh-hant")
		{
			Self::ZhHant
		} else if lower.starts_with("zh") {
			Self::ZhHans
		} else if lower.starts_with("ko") {
			Self::Ko
		} else if lower.starts_with("es") {
			Self::Es
		} else if lower.starts_with("ru") {
			Self::Ru
		} else if lower.starts_with("de") {
			Self::De
		} else if lower.starts_with("fr") {
			Self::Fr
		} else {
			Self::En
		}
	}

	pub const fn short_code(self) -> &'static str {
		match self {
			Self::Ja => "JA",
			Self::En => "EN",
			Self::ZhHans => "简中",
			Self::ZhHant => "繁中",
			Self::Ko => "KO",
			Self::Es => "ES",
			Self::Ru => "RU",
			Self::De => "DE",
			Self::Fr => "FR",
		}
	}

	pub const fn native_name(self) -> &'static str {
		match self {
			Self::Ja => "日本語",
			Self::En => "English",
			Self::ZhHans => "简体中文",
			Self::ZhHant => "繁體中文",
			Self::Ko => "한국어",
			Self::Es => "Español",
			Self::Ru => "Русский",
			Self::De => "Deutsch",
			Self::Fr => "Français",
		}
	}

	pub const fn strings(self) -> &'static Strings {
		match self {
			Self::Ja => &JA,
			Self::En => &EN,
			Self::ZhHans => &ZH_HANS,
			Self::ZhHant => &ZH_HANT,
			Self::Ko => &KO,
			Self::Es => &ES,
			Self::Ru => &RU,
			Self::De => &DE,
			Self::Fr => &FR,
		}
	}
}

pub struct Strings {
	pub window_title: &'static str,
	pub header_idle: &'static str,
	pub tracks_suffix: &'static str,
	pub select_bookmark: &'static str,
	pub url_hint: &'static str,
	pub btn_load: &'static str,
	pub btn_save: &'static str,
	pub btn_remove: &'static str,
	pub btn_open_local: &'static str,
	pub err_title: &'static str,
	pub ok: &'static str,
	pub now_placeholder: &'static str,
	pub status_ready: &'static str,
	pub status_missing_tools: &'static str,
	pub status_loading: &'static str,
	pub status_fetching_audio: &'static str,
	pub status_starting_player: &'static str,
	pub status_playing_native: &'static str,
	pub status_playing_mpv: &'static str,
	pub status_buffering: &'static str,
	pub status_paused: &'static str,
	pub status_stopped: &'static str,
	pub status_track_error: &'static str,
	pub err_load_first: &'static str,
	pub err_save_prefix: &'static str,
	pub err_queue_write_prefix: &'static str,
	pub tip_play: &'static str,
	pub tip_prev: &'static str,
	pub tip_play_pause: &'static str,
	pub tip_next: &'static str,
	pub tip_stop: &'static str,
	pub tip_shuffle_on: &'static str,
	pub tip_shuffle_off: &'static str,
	pub tip_repeat_off: &'static str,
	pub tip_repeat_all: &'static str,
	pub tip_repeat_one: &'static str,
	pub tip_repeat_ab: &'static str,
	pub tip_ab_set_a: &'static str,
	pub tip_ab_set_b: &'static str,
	pub tip_ab_clear: &'static str,
	pub tip_volume: &'static str,
	pub tip_mute: &'static str,
	pub tip_language: &'static str,
	pub tip_seek: &'static str,
	pub search_hint: &'static str,
	pub tip_case_sensitive: &'static str,
	pub tip_clear_search: &'static str,
	pub status_loading_more: &'static str,
	pub err_invalid_input: &'static str,
	pub err_ytdlp_not_found: &'static str,
	pub err_cancelled: &'static str,
	pub err_timeout: &'static str,
	pub err_load_failed: &'static str,
}

static JA: Strings = Strings {
	window_title: "Eco Music · 音声プレーヤー",
	header_idle: "AUDIO / LEGACY GUI",
	tracks_suffix: "曲",
	select_bookmark: "登録済みリストを選択",
	url_hint: "URL / ローカルパス または論理式 (A) | (B), (A) & (B), (A) - (B)",
	btn_load: "取得",
	btn_save: "登録",
	btn_remove: "削除",
	btn_open_local: "ローカル",
	err_title: "エラー",
	ok: "OK",
	now_placeholder: "音楽リンクまたはローカルパスを入力・貼り付けしてください",
	status_ready: "準備完了",
	#[cfg(target_os = "linux")]
	status_missing_tools: "yt-dlp と curl / libopus（または mpv）が必要です。",
	#[cfg(not(target_os = "linux"))]
	status_missing_tools: "FFmpegが必要です。",
	status_loading: "読み込み中…",
	status_fetching_audio: "音声を取得中…",
	status_starting_player: "プレーヤーを起動中…",
	status_playing_native: "再生中 · ネイティブ音声 / 次曲先読み",
	status_playing_mpv: "再生中 · mpvフォールバック",
	status_buffering: "バッファ補充中…",
	status_paused: "一時停止",
	status_stopped: "停止中",
	status_track_error: "この曲を再生できません。次の曲へ進みます。",
	err_load_first: "先にこのリスト・音源を取得してください",
	err_save_prefix: "保存エラー",
	err_queue_write_prefix: "再生キューを書き込めません",
	tip_play: "最初から再生（再シャッフル）",
	tip_prev: "前の曲",
	tip_play_pause: "再生 / 一時停止",
	tip_next: "次の曲",
	tip_stop: "停止",
	tip_shuffle_on: "シャッフル: ON",
	tip_shuffle_off: "シャッフル: OFF",
	tip_repeat_off: "リピート: なし (No Repeat)",
	tip_repeat_all: "リピート: 全曲 (Repeat)",
	tip_repeat_one: "リピート: 1曲 (Repeat One)",
	tip_repeat_ab: "リピート: A-B 区間（始点:赤 / 終点:青）",
	tip_ab_set_a: "現在位置を始点 A（赤）に設定",
	tip_ab_set_b: "現在位置を終点 B（青）に設定",
	tip_ab_clear: "A-B 区間を解除",
	tip_volume: "音量",
	tip_mute: "ミュート切替",
	tip_language: "表示言語",
	tip_seek: "左ドラッグ:シーク / 右クリック・Shift+クリック:赤A・青B区間設定",
	search_hint: "曲名検索（PCRE 正規表現対応）",
	tip_case_sensitive: "大文字・小文字を区別 (Aa)",
	tip_clear_search: "検索をクリア",
	status_loading_more: "次の100件を読み込み中…",
	err_invalid_input: "有効な音楽URL（YouTube / Spotify / Apple Music / SoundCloud / Bandcamp 等）またはローカルパスを入力してください",
	err_ytdlp_not_found: "yt-dlp が見つかりません。依存パッケージを導入してください。",
	err_cancelled: "取得を中止しました",
	err_timeout: "取得がタイムアウトしました",
	err_load_failed: "音源・リストを取得できませんでした。公開設定や通信を確認してください。",
};

static EN: Strings = Strings {
	window_title: "Eco Music · Audio Player",
	header_idle: "AUDIO / LEGACY GUI",
	tracks_suffix: " tracks",
	select_bookmark: "Saved playlists",
	url_hint: "URL / local path or set expression: (A) | (B), (A) & (B), (A) - (B)",
	btn_load: "Load",
	btn_save: "Save",
	btn_remove: "Delete",
	btn_open_local: "Local",
	err_title: "Error",
	ok: "OK",
	now_placeholder: "Paste a music link or local file/folder path",
	status_ready: "Ready",
	#[cfg(target_os = "linux")]
	status_missing_tools: "yt-dlp and curl / libopus (or mpv) are required.",
	#[cfg(not(target_os = "linux"))]
	status_missing_tools: "FFmpeg is required.",
	status_loading: "Loading…",
	status_fetching_audio: "Loading audio…",
	status_starting_player: "Starting player…",
	status_playing_native: "Playing · Native Audio / Next Preloaded",
	status_playing_mpv: "Playing · mpv fallback",
	status_buffering: "Buffering…",
	status_paused: "Paused",
	status_stopped: "Stopped",
	status_track_error: "Unable to play this track. Skipping to next.",
	err_load_first: "Load this URL or folder before saving",
	err_save_prefix: "Save error",
	err_queue_write_prefix: "Cannot write queue",
	tip_play: "Play / Restart queue",
	tip_prev: "Previous track",
	tip_play_pause: "Play / Pause",
	tip_next: "Next track",
	tip_stop: "Stop",
	tip_shuffle_on: "Shuffle: ON",
	tip_shuffle_off: "Shuffle: OFF",
	tip_repeat_off: "No Repeat",
	tip_repeat_all: "Repeat All",
	tip_repeat_one: "Repeat One",
	tip_repeat_ab: "A-B Loop Repeat (Red A → Blue B)",
	tip_ab_set_a: "Set loop start A (Red) at current time",
	tip_ab_set_b: "Set loop end B (Blue) at current time",
	tip_ab_clear: "Clear A-B loop",
	tip_volume: "Volume",
	tip_mute: "Toggle mute",
	tip_language: "Language",
	tip_seek: "Drag to seek · Right-click / Shift+Click to set Red A / Blue B loop",
	search_hint: "Search tracks (PCRE regex supported)",
	tip_case_sensitive: "Match case (Aa)",
	tip_clear_search: "Clear search",
	status_loading_more: "Loading next 100 tracks…",
	err_invalid_input: "Enter a valid music URL (YouTube / Spotify / Apple Music / SoundCloud / Bandcamp) or local path.",
	err_ytdlp_not_found: "yt-dlp not found. Please install the required dependencies.",
	err_cancelled: "Loading cancelled",
	err_timeout: "Loading timed out",
	err_load_failed: "Failed to load source. Check visibility, network, or yt-dlp updates.",
};

static ZH_HANS: Strings = Strings {
	window_title: "Eco Music · 音频播放器",
	header_idle: "AUDIO / LEGACY GUI",
	tracks_suffix: " 首",
	select_bookmark: "已保存播放列表",
	url_hint: "链接（YouTube / Spotify / Apple Music / SoundCloud / Bandcamp）或本地路径",
	btn_load: "获取",
	btn_save: "收藏",
	btn_remove: "删除",
	btn_open_local: "本地",
	err_title: "错误",
	ok: "确定",
	now_placeholder: "请输入或粘贴音乐链接、本地文件或文件夹路径",
	status_ready: "就绪",
	#[cfg(target_os = "linux")]
	status_missing_tools: "需要 yt-dlp 和 curl / libopus（或 mpv）。",
	#[cfg(not(target_os = "linux"))]
	status_missing_tools: "需要 FFmpeg。",
	status_loading: "正在加载…",
	status_fetching_audio: "正在获取音频…",
	status_starting_player: "正在启动播放器…",
	status_playing_native: "播放中 · 原生音频 / 下一首已预载",
	status_playing_mpv: "播放中 · mpv 回退",
	status_buffering: "缓冲中…",
	status_paused: "已暂停",
	status_stopped: "已停止",
	status_track_error: "无法播放此曲目，正在跳至下一首。",
	err_load_first: "请先获取此列表或音频源",
	err_save_prefix: "保存错误",
	err_queue_write_prefix: "无法写入播放队列",
	tip_play: "播放 / 重新开始",
	tip_prev: "上一首",
	tip_play_pause: "播放 / 暂停",
	tip_next: "下一首",
	tip_stop: "停止",
	tip_shuffle_on: "随机播放: 开",
	tip_shuffle_off: "随机播放: 关",
	tip_repeat_off: "不循环",
	tip_repeat_all: "列表循环",
	tip_repeat_one: "单曲循环",
	tip_repeat_ab: "A-B 区间循环（红起点 → 蓝终点）",
	tip_ab_set_a: "将当前时间设为起点 A（红）",
	tip_ab_set_b: "将当前时间设为终点 B（蓝）",
	tip_ab_clear: "清除 A-B 区间",
	tip_volume: "音量",
	tip_mute: "静音切换",
	tip_language: "语言",
	tip_seek: "点击或拖动以跳转播放进度",
	search_hint: "搜索曲目（支持 PCRE 正则表达式）",
	tip_case_sensitive: "区分大小写 (Aa)",
	tip_clear_search: "清除搜索",
	status_loading_more: "正在加载接下来 100 首…",
	err_invalid_input: "请输入有效的音乐链接（YouTube / Spotify / Apple Music / SoundCloud / Bandcamp 等）或本地路径。",
	err_ytdlp_not_found: "未找到 yt-dlp，请先安装依赖软件。",
	err_cancelled: "已取消加载",
	err_timeout: "加载超时",
	err_load_failed: "无法加载列表或音频源，请检查网络或公开权限。",
};

static ZH_HANT: Strings = Strings {
	window_title: "Eco Music · 音訊播放器",
	header_idle: "AUDIO / LEGACY GUI",
	tracks_suffix: " 首",
	select_bookmark: "已儲存播放清單",
	url_hint: "連結（YouTube / Spotify / Apple Music / SoundCloud / Bandcamp）或本機路徑",
	btn_load: "取得",
	btn_save: "收藏",
	btn_remove: "刪除",
	btn_open_local: "本機",
	err_title: "錯誤",
	ok: "確定",
	now_placeholder: "請輸入或貼上音樂連結、本機檔案或資料夾路徑",
	status_ready: "就緒",
	#[cfg(target_os = "linux")]
	status_missing_tools: "需要 yt-dlp 與 curl / libopus（或 mpv）。",
	#[cfg(not(target_os = "linux"))]
	status_missing_tools: "需要 FFmpeg。",
	status_loading: "載入中…",
	status_fetching_audio: "正在取得音訊…",
	status_starting_player: "正在啟動播放器…",
	status_playing_native: "播放中 · 原生音訊 / 下一首已預載",
	status_playing_mpv: "播放中 · mpv 備援",
	status_buffering: "緩衝中…",
	status_paused: "已暫停",
	status_stopped: "已停止",
	status_track_error: "無法播放此曲目，跳至下一首。",
	err_load_first: "請先取得此清單或音訊來源",
	err_save_prefix: "儲存錯誤",
	err_queue_write_prefix: "無法寫入播放佇列",
	tip_play: "播放 / 重新開始",
	tip_prev: "上一首",
	tip_play_pause: "播放 / 暫停",
	tip_next: "下一首",
	tip_stop: "停止",
	tip_shuffle_on: "隨機播放: 開",
	tip_shuffle_off: "隨機播放: 關",
	tip_repeat_off: "不重複",
	tip_repeat_all: "全部重複",
	tip_repeat_one: "單曲重複",
	tip_repeat_ab: "A-B 區間重複（紅起點 → 藍終點）",
	tip_ab_set_a: "將目前時間設為起點 A（紅）",
	tip_ab_set_b: "將目前時間設為終點 B（藍）",
	tip_ab_clear: "清除 A-B 區間",
	tip_volume: "音量",
	tip_mute: "靜音切換",
	tip_language: "語言",
	tip_seek: "點擊或拖曳以調整播放進度",
	search_hint: "搜尋曲目（支援 PCRE 正規表示式）",
	tip_case_sensitive: "區分大小寫 (Aa)",
	tip_clear_search: "清除搜尋",
	status_loading_more: "正在載入接下來 100 首…",
	err_invalid_input: "請輸入有效的音樂連結（YouTube / Spotify / Apple Music / SoundCloud / Bandcamp 等）或本機路徑。",
	err_ytdlp_not_found: "找不到 yt-dlp，請先安裝相依套件。",
	err_cancelled: "已取消載入",
	err_timeout: "載入逾時",
	err_load_failed: "無法載入清單或音訊來源，請檢查網路與公開設定。",
};

static KO: Strings = Strings {
	window_title: "Eco Music · 오디오 플레이어",
	header_idle: "AUDIO / LEGACY GUI",
	tracks_suffix: "곡",
	select_bookmark: "저장된 재생목록",
	url_hint: "URL (YouTube / Spotify / Apple Music / SoundCloud / Bandcamp) 또는 로컬 경로",
	btn_load: "불러오기",
	btn_save: "저장",
	btn_remove: "삭제",
	btn_open_local: "로컬",
	err_title: "오류",
	ok: "확인",
	now_placeholder: "음악 링크 또는 로컬 파일/폴더 경로를 붙여넣으세요",
	status_ready: "준비 완료",
	#[cfg(target_os = "linux")]
	status_missing_tools: "yt-dlp 및 curl / libopus(또는 mpv)가 필요합니다.",
	#[cfg(not(target_os = "linux"))]
	status_missing_tools: "FFmpeg가 필요합니다.",
	status_loading: "불러오는 중…",
	status_fetching_audio: "오디오 가져오는 중…",
	status_starting_player: "플레이어 시작 중…",
	status_playing_native: "재생 중 · 네이티브 오디오 / 다음 곡 미리 로드됨",
	status_playing_mpv: "재생 중 · mpv 폴백",
	status_buffering: "버퍼링 중…",
	status_paused: "일시정지",
	status_stopped: "정지됨",
	status_track_error: "이 곡을 재생할 수 없습니다. 다음 곡으로 넘어갑니다.",
	err_load_first: "먼저 이 목록 또는 음원을 불러오세요",
	err_save_prefix: "저장 오류",
	err_queue_write_prefix: "재생 대기열을 쓸 수 없습니다",
	tip_play: "재생 / 처음부터",
	tip_prev: "이전 곡",
	tip_play_pause: "재생 / 일시정지",
	tip_next: "다음 곡",
	tip_stop: "정지",
	tip_shuffle_on: "셔플: 켜짐",
	tip_shuffle_off: "셔플: 꺼짐",
	tip_repeat_off: "반복 없음",
	tip_repeat_all: "전체 반복",
	tip_repeat_one: "한 곡 반복",
	tip_repeat_ab: "A-B 구간 반복 (빨강 A → 파랑 B)",
	tip_ab_set_a: "현재 위치를 시작점 A(빨강)로 설정",
	tip_ab_set_b: "현재 위치를 종료점 B(파랑)로 설정",
	tip_ab_clear: "A-B 구간 해제",
	tip_volume: "볼륨",
	tip_mute: "음소거 전환",
	tip_language: "언어",
	tip_seek: "클릭 또는 드래그하여 재생 위치 이동",
	search_hint: "트랙 검색 (PCRE 정규식 지원)",
	tip_case_sensitive: "대소문자 구분 (Aa)",
	tip_clear_search: "검색 지우기",
	status_loading_more: "다음 100곡 불러오는 중…",
	err_invalid_input: "유효한 음악 URL(YouTube / Spotify / Apple Music / SoundCloud / Bandcamp 등) 또는 로컬 경로를 입력하세요.",
	err_ytdlp_not_found: "yt-dlp를 찾을 수 없습니다. 필수 패키지를 설치하세요.",
	err_cancelled: "불러오기가 취소되었습니다",
	err_timeout: "불러오기 시간이 초과되었습니다",
	err_load_failed: "목록 또는 음원을 불러오지 못했습니다. 네트워크와 공개 설정을 확인하세요.",
};

static ES: Strings = Strings {
	window_title: "Eco Music · Reproductor",
	header_idle: "AUDIO / LEGACY GUI",
	tracks_suffix: " pistas",
	select_bookmark: "Listas guardadas",
	url_hint: "URL (YouTube / Spotify / Apple Music / SoundCloud / Bandcamp) o ruta local",
	btn_load: "Cargar",
	btn_save: "Guardar",
	btn_remove: "Eliminar",
	btn_open_local: "Local",
	err_title: "Error",
	ok: "Aceptar",
	now_placeholder: "Pega un enlace de música o ruta de archivo/carpeta local",
	status_ready: "Listo",
	#[cfg(target_os = "linux")]
	status_missing_tools: "Se requiere yt-dlp y curl / libopus (o mpv).",
	#[cfg(not(target_os = "linux"))]
	status_missing_tools: "Se requiere FFmpeg.",
	status_loading: "Cargando…",
	status_fetching_audio: "Obteniendo audio…",
	status_starting_player: "Iniciando reproductor…",
	status_playing_native: "Reproduciendo · Audio nativo / Siguiente precargado",
	status_playing_mpv: "Reproduciendo · mpv",
	status_buffering: "Almacenando en búfer…",
	status_paused: "En pausa",
	status_stopped: "Detenido",
	status_track_error: "No se puede reproducir esta pista. Saltando…",
	err_load_first: "Carga esta URL o carpeta antes de guardar",
	err_save_prefix: "Error al guardar",
	err_queue_write_prefix: "No se puede escribir la cola",
	tip_play: "Reproducir / Reiniciar cola",
	tip_prev: "Pista anterior",
	tip_play_pause: "Reproducir / Pausar",
	tip_next: "Pista siguiente",
	tip_stop: "Detener",
	tip_shuffle_on: "Aleatorio: SÍ",
	tip_shuffle_off: "Aleatorio: NO",
	tip_repeat_off: "Sin repetición",
	tip_repeat_all: "Repetir todo",
	tip_repeat_one: "Repetir una pista",
	tip_repeat_ab: "Repetición A-B (Rojo A → Azul B)",
	tip_ab_set_a: "Fijar inicio A (Rojo) aquí",
	tip_ab_set_b: "Fijar fin B (Azul) aquí",
	tip_ab_clear: "Borrar bucle A-B",
	tip_volume: "Volumen",
	tip_mute: "Silenciar",
	tip_language: "Idioma",
	tip_seek: "Haz clic o arrastra para buscar",
	search_hint: "Buscar pistas (admite regex PCRE)",
	tip_case_sensitive: "Distinguir mayúsculas/minúsculas (Aa)",
	tip_clear_search: "Limpiar búsqueda",
	status_loading_more: "Cargando siguientes 100 pistas…",
	err_invalid_input: "Introduce una URL de música válida (YouTube / Spotify / Apple Music / SoundCloud / Bandcamp) o ruta local.",
	err_ytdlp_not_found: "No se encontró yt-dlp. Instala las dependencias requeridas.",
	err_cancelled: "Carga cancelada",
	err_timeout: "Tiempo de carga agotado",
	err_load_failed: "No se pudo cargar la fuente. Revisa la red o la visibilidad.",
};

static RU: Strings = Strings {
	window_title: "Eco Music · Аудиоплеер",
	header_idle: "AUDIO / LEGACY GUI",
	tracks_suffix: " трек.",
	select_bookmark: "Сохранённые плейлисты",
	url_hint: "URL (YouTube / Spotify / Apple Music / SoundCloud / Bandcamp) или локальный путь",
	btn_load: "Загрузить",
	btn_save: "Сохранить",
	btn_remove: "Удалить",
	btn_open_local: "Файл",
	err_title: "Ошибка",
	ok: "OK",
	now_placeholder: "Вставьте ссылку на музыку или путь к файлу/папке",
	status_ready: "Готово",
	#[cfg(target_os = "linux")]
	status_missing_tools: "Требуются yt-dlp и curl / libopus (или mpv).",
	#[cfg(not(target_os = "linux"))]
	status_missing_tools: "Требуется FFmpeg.",
	status_loading: "Загрузка…",
	status_fetching_audio: "Получение аудио…",
	status_starting_player: "Запуск плеера…",
	status_playing_native: "Воспроизведение · Нативное аудио / Предзагрузка",
	status_playing_mpv: "Воспроизведение · mpv",
	status_buffering: "Буферизация…",
	status_paused: "Пауза",
	status_stopped: "Остановлено",
	status_track_error: "Не удалось воспроизвести трек. Переход к следующему.",
	err_load_first: "Сначала загрузите этот список или источник",
	err_save_prefix: "Ошибка сохранения",
	err_queue_write_prefix: "Не удалось записать очередь",
	tip_play: "Воспроизвести / Перезапустить",
	tip_prev: "Предыдущий трек",
	tip_play_pause: "Воспроизвести / Пауза",
	tip_next: "Следующий трек",
	tip_stop: "Стоп",
	tip_shuffle_on: "Перемешивание: ВКЛ",
	tip_shuffle_off: "Перемешивание: ВЫКЛ",
	tip_repeat_off: "Без повтора",
	tip_repeat_all: "Повтор списка",
	tip_repeat_one: "Повтор одного трека",
	tip_repeat_ab: "Повтор участка A-B (Красный A → Синий B)",
	tip_ab_set_a: "Установить начало A (красный)",
	tip_ab_set_b: "Установить конец B (синий)",
	tip_ab_clear: "Сбросить A-B",
	tip_volume: "Громкость",
	tip_mute: "Выключить звук",
	tip_language: "Язык",
	tip_seek: "Нажмите или перетащите для перемотки",
	search_hint: "Поиск треков (поддержка PCRE regex)",
	tip_case_sensitive: "Учитывать регистр (Aa)",
	tip_clear_search: "Очистить поиск",
	status_loading_more: "Загрузка следующих 100 треков…",
	err_invalid_input: "Введите корректную ссылку (YouTube / Spotify / Apple Music / SoundCloud / Bandcamp) или локальный путь.",
	err_ytdlp_not_found: "yt-dlp не найден. Установите необходимые зависимости.",
	err_cancelled: "Загрузка отменена",
	err_timeout: "Превышено время ожидания загрузки",
	err_load_failed: "Не удалось загрузить источник. Проверьте сеть и доступность.",
};

static DE: Strings = Strings {
	window_title: "Eco Music · Audioplayer",
	header_idle: "AUDIO / LEGACY GUI",
	tracks_suffix: " Titel",
	select_bookmark: "Gespeicherte Listen",
	url_hint: "URL (YouTube / Spotify / Apple Music / SoundCloud / Bandcamp) oder lokaler Pfad",
	btn_load: "Laden",
	btn_save: "Speichern",
	btn_remove: "Löschen",
	btn_open_local: "Lokal",
	err_title: "Fehler",
	ok: "OK",
	now_placeholder: "Musik-Link oder lokalen Datei-/Ordnerpfad einfügen",
	status_ready: "Bereit",
	#[cfg(target_os = "linux")]
	status_missing_tools: "yt-dlp und curl / libopus (oder mpv) erforderlich.",
	#[cfg(not(target_os = "linux"))]
	status_missing_tools: "FFmpeg erforderlich.",
	status_loading: "Wird geladen…",
	status_fetching_audio: "Audio wird geladen…",
	status_starting_player: "Player wird gestartet…",
	status_playing_native: "Wiedergabe · Nativ / Nächster vorgeladen",
	status_playing_mpv: "Wiedergabe · mpv",
	status_buffering: "Puffern…",
	status_paused: "Pausiert",
	status_stopped: "Gestoppt",
	status_track_error: "Titel nicht abspielbar. Nächster Titel…",
	err_load_first: "Quelle vor dem Speichern zuerst laden",
	err_save_prefix: "Speicherfehler",
	err_queue_write_prefix: "Warteschlange nicht schreibbar",
	tip_play: "Abspielen / Neu starten",
	tip_prev: "Vorheriger Titel",
	tip_play_pause: "Abspielen / Pause",
	tip_next: "Nächster Titel",
	tip_stop: "Stopp",
	tip_shuffle_on: "Zufallswiedergabe: EIN",
	tip_shuffle_off: "Zufallswiedergabe: AUS",
	tip_repeat_off: "Keine Wiederholung",
	tip_repeat_all: "Alle wiederholen",
	tip_repeat_one: "Einen Titel wiederholen",
	tip_repeat_ab: "A-B-Schleife (Rot A → Blau B)",
	tip_ab_set_a: "Startpunkt A (Rot) setzen",
	tip_ab_set_b: "Endpunkt B (Blau) setzen",
	tip_ab_clear: "A-B-Schleife löschen",
	tip_volume: "Lautstärke",
	tip_mute: "Stummschalten",
	tip_language: "Sprache",
	tip_seek: "Klicken oder ziehen zum Spulen",
	search_hint: "Titel suchen (PCRE-Regex unterstützt)",
	tip_case_sensitive: "Groß-/Kleinschreibung beachten (Aa)",
	tip_clear_search: "Suche leeren",
	status_loading_more: "Lade nächste 100 Titel…",
	err_invalid_input: "Gültige Musik-URL (YouTube / Spotify / Apple Music / SoundCloud / Bandcamp) oder lokalen Pfad eingeben.",
	err_ytdlp_not_found: "yt-dlp nicht gefunden. Bitte Abhängigkeiten installieren.",
	err_cancelled: "Laden abgebrochen",
	err_timeout: "Zeitüberschreitung beim Laden",
	err_load_failed: "Quelle konnte nicht geladen werden. Netzwerk und Sichtbarkeit prüfen.",
};

static FR: Strings = Strings {
	window_title: "Eco Music · Lecteur audio",
	header_idle: "AUDIO / LEGACY GUI",
	tracks_suffix: " pistes",
	select_bookmark: "Listes enregistrées",
	url_hint: "URL (YouTube / Spotify / Apple Music / SoundCloud / Bandcamp) ou chemin local",
	btn_load: "Charger",
	btn_save: "Enregistrer",
	btn_remove: "Supprimer",
	btn_open_local: "Local",
	err_title: "Erreur",
	ok: "OK",
	now_placeholder: "Collez un lien musical ou un chemin local",
	status_ready: "Prêt",
	#[cfg(target_os = "linux")]
	status_missing_tools: "yt-dlp et curl / libopus (ou mpv) sont requis.",
	#[cfg(not(target_os = "linux"))]
	status_missing_tools: "FFmpeg est requis.",
	status_loading: "Chargement…",
	status_fetching_audio: "Chargement audio…",
	status_starting_player: "Démarrage du lecteur…",
	status_playing_native: "Lecture · Audio natif / Suivant préchargé",
	status_playing_mpv: "Lecture · mpv",
	status_buffering: "Mise en mémoire tampon…",
	status_paused: "En pause",
	status_stopped: "Arrêté",
	status_track_error: "Impossible de lire cette piste. Piste suivante…",
	err_load_first: "Chargez d'abord cette source avant d'enregistrer",
	err_save_prefix: "Erreur d'enregistrement",
	err_queue_write_prefix: "Impossible d'écrire la file",
	tip_play: "Lire / Redémarrer",
	tip_prev: "Piste précédente",
	tip_play_pause: "Lecture / Pause",
	tip_next: "Piste suivante",
	tip_stop: "Arrêter",
	tip_shuffle_on: "Aléatoire : ACTIVÉ",
	tip_shuffle_off: "Aléatoire : DÉSACTIVÉ",
	tip_repeat_off: "Pas de répétition",
	tip_repeat_all: "Tout répéter",
	tip_repeat_one: "Répéter une piste",
	tip_repeat_ab: "Boucle A-B (Rouge A → Bleu B)",
	tip_ab_set_a: "Définir le début A (Rouge)",
	tip_ab_set_b: "Définir la fin B (Bleu)",
	tip_ab_clear: "Effacer la boucle A-B",
	tip_volume: "Volume",
	tip_mute: "Muet",
	tip_language: "Langue",
	tip_seek: "Cliquez ou glissez pour avancer/reculer",
	search_hint: "Rechercher des pistes (regex PCRE pris en charge)",
	tip_case_sensitive: "Respecter la casse (Aa)",
	tip_clear_search: "Effacer la recherche",
	status_loading_more: "Chargement des 100 pistes suivantes…",
	err_invalid_input: "Saisissez une URL musicale valide (YouTube / Spotify / Apple Music / SoundCloud / Bandcamp) ou un chemin local.",
	err_ytdlp_not_found: "yt-dlp introuvable. Veuillez installer les dépendances requises.",
	err_cancelled: "Chargement annulé",
	err_timeout: "Délai de chargement dépassé",
	err_load_failed: "Impossible de charger la source. Vérifiez le réseau ou la visibilité.",
};

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn detects_locales_accurately() {
		assert_eq!(Lang::from_locale("ja_JP.UTF-8"), Lang::Ja);
		assert_eq!(Lang::from_locale("en_US.UTF-8"), Lang::En);
		assert_eq!(Lang::from_locale("zh_CN.UTF-8"), Lang::ZhHans);
		assert_eq!(Lang::from_locale("zh_SG.UTF-8"), Lang::ZhHans);
		assert_eq!(Lang::from_locale("zh_TW.UTF-8"), Lang::ZhHant);
		assert_eq!(Lang::from_locale("zh_HK.UTF-8"), Lang::ZhHant);
		assert_eq!(Lang::from_locale("ko_KR.UTF-8"), Lang::Ko);
		assert_eq!(Lang::from_locale("es_ES.UTF-8"), Lang::Es);
		assert_eq!(Lang::from_locale("ru_RU.UTF-8"), Lang::Ru);
		assert_eq!(Lang::from_locale("de_DE.UTF-8"), Lang::De);
		assert_eq!(Lang::from_locale("fr_FR.UTF-8"), Lang::Fr);
	}

	#[test]
	fn every_language_has_non_empty_strings() {
		for lang in Lang::ALL {
			let s = lang.strings();
			assert!(!s.window_title.is_empty());
			assert!(!s.tip_repeat_off.is_empty());
			assert!(!s.tip_repeat_all.is_empty());
			assert!(!s.tip_repeat_one.is_empty());
			assert!(!s.tip_volume.is_empty());
		}
	}
}
