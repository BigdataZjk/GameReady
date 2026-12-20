use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Deserializer, Serialize};
use sysinfo::{ProcessRefreshKind, RefreshKind, System, UpdateKind};
use tauri::{AppHandle, Emitter};

const BUY_MIN_DELAY: Duration = Duration::from_millis(220);
const BUY_RMS_MIN_DELAY: Duration = Duration::from_millis(380);
const BUY_MAX_DELAY: Duration = Duration::from_millis(2400);
const BUY_SETTLE_EVERY: usize = 8;
const BUY_SETTLE_DELAY: Duration = Duration::from_millis(550);
const BUY_MAX_CONSECUTIVE_FAILURES: usize = 3;

const DISENCHANT_DELAY: Duration = Duration::from_millis(260);
const DISENCHANT_CHUNK: u32 = 5;

const CAPSULE_OPEN_DELAY: Duration = Duration::from_millis(260);
const CAPSULE_SETTLE_DELAY: Duration = Duration::from_millis(320);
const CAPSULE_SETTLE_POLLS: usize = 3;

const RETRY_BACKOFF_SECS: &[u64] = &[1, 2];
const FINAL_WALLET_TIMEOUT: Duration = Duration::from_secs(2);
const WALLET_SETTLE_RETRY_DELAY: Duration = Duration::from_millis(250);
const WALLET_SETTLE_MAX_RETRIES: usize = 2;
const MAX_FAILURE_REASONS: usize = 5;

#[derive(Default)]
struct TaskRuntimeState {
    active_run_id: Option<u64>,
    current: Option<LolToolProgress>,
    app: Option<AppHandle>,
}

static TASK_RUNNING: AtomicBool = AtomicBool::new(false);
static TASK_GEN: AtomicU64 = AtomicU64::new(0);
static TASK_CANCEL: AtomicBool = AtomicBool::new(false);
static TASK_CANCEL_NOTIFY: LazyLock<tokio::sync::Notify> = LazyLock::new(tokio::sync::Notify::new);
static TASK_STATE: LazyLock<Mutex<TaskRuntimeState>> =
    LazyLock::new(|| Mutex::new(TaskRuntimeState::default()));
static CONFIG_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));
static LCU_CREDS_CACHE: LazyLock<Mutex<Option<(LcuCredentials, Instant)>>> =
    LazyLock::new(|| Mutex::new(None));
static LCU_OFFLINE_CACHE: LazyLock<Mutex<Option<Instant>>> = LazyLock::new(|| Mutex::new(None));
static LCU_DISCOVER_LOCK: LazyLock<tokio::sync::Mutex<()>> =
    LazyLock::new(|| tokio::sync::Mutex::new(()));
static ICON_INFLIGHT: LazyLock<Mutex<HashMap<i32, Arc<tokio::sync::Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static DISENCHANT_CAPABILITY_CACHE: LazyLock<Mutex<HashMap<String, (Instant, bool)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
const LCU_CREDS_CACHE_TTL: Duration = Duration::from_secs(10);
const LCU_OFFLINE_CACHE_TTL: Duration = Duration::from_millis(2500);
const DISENCHANT_CACHE_TTL: Duration = Duration::from_secs(120);

static LCU_READ_HTTP: LazyLock<Result<reqwest::Client, String>> = LazyLock::new(|| {
    reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .no_proxy()
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(10))
        .pool_idle_timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| format!("创建本地客户端只读连接失败：{e}"))
});

static LCU_WRITE_HTTP: LazyLock<Result<reqwest::Client, String>> = LazyLock::new(|| {
    reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .no_proxy()
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(10))
        .pool_max_idle_per_host(0)
        .build()
        .map_err(|e| format!("创建本地客户端写入连接失败：{e}"))
});

fn lock_mutex<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CachedChampion {
    pub id: i32,
    pub name: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub be_price: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LolToolsConfig {
    #[serde(default)]
    pub priority_champions: Vec<i32>,
    #[serde(default = "default_fill_cheapest")]
    pub fill_cheapest_after_priority: bool,
    #[serde(default)]
    pub stop_on_unaffordable_priority: bool,
    #[serde(default)]
    pub champions_cache: Vec<CachedChampion>,
}

fn default_fill_cheapest() -> bool {
    true
}

impl Default for LolToolsConfig {
    fn default() -> Self {
        Self {
            priority_champions: Vec::new(),
            fill_cheapest_after_priority: true,
            stop_on_unaffordable_priority: false,
            champions_cache: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChampionEntry {
    pub id: i32,
    pub name: String,
    pub tags: Vec<String>,
    pub be_price: u64,
    pub original_price: u64,
    pub owned: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LolToolProgress {
    pub task: String,
    pub running: bool,
    pub done: usize,
    pub total: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub essence_delta: i64,
    pub message: String,
    pub finished: bool,
    pub cancelled: bool,
    pub run_id: u64,
    pub phase: String,
    pub stopping: bool,
    pub current_item: Option<String>,
    pub remaining_essence: Option<u64>,
    pub retry_in_secs: Option<u64>,
    pub skipped: usize,
    pub failure_reasons: Vec<String>,
}

impl LolToolProgress {
    fn new(task: &str, run_id: u64, phase: &str, message: impl Into<String>) -> Self {
        Self {
            task: task.to_string(),
            running: true,
            done: 0,
            total: 0,
            succeeded: 0,
            failed: 0,
            essence_delta: 0,
            message: message.into(),
            finished: false,
            cancelled: false,
            run_id,
            phase: phase.to_string(),
            stopping: false,
            current_item: None,
            remaining_essence: None,
            retry_in_secs: None,
            skipped: 0,
            failure_reasons: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LolToolsSnapshot {
    pub client_connected: bool,
    pub client_state: String,
    pub client_error: Option<String>,
    pub blue_essence: Option<u64>,
    pub orange_essence: Option<u64>,
    pub champions: Vec<ChampionEntry>,
    pub priority_champions: Vec<i32>,
    pub fill_cheapest_after_priority: bool,
    pub stop_on_unaffordable_priority: bool,
    pub be_loot_count: usize,
    pub be_capsule_count: usize,
    pub be_shard_count: usize,
    pub be_perm_count: usize,
    pub be_expected_essence: u64,
    pub oe_loot_count: usize,
    pub oe_skin_shard_count: usize,
    pub oe_statstone_count: usize,
    pub oe_other_count: usize,
    pub oe_expected_essence: u64,
    pub oe_expected_essence_no_statstones: u64,
    pub running_task: Option<LolToolProgress>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LcuCredentials {
    pub port: u16,
    pub token: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LockfileEntry {
    pid: Option<u32>,
    creds: LcuCredentials,
}

fn null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
}

fn deserialize_loot_tags<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let val = Option::<serde_json::Value>::deserialize(deserializer)?;
    let Some(v) = val else {
        return Ok(Vec::new());
    };
    match v {
        serde_json::Value::Array(arr) => Ok(arr
            .into_iter()
            .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect()),
        serde_json::Value::String(s) => Ok(s
            .split(',')
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect()),
        _ => Ok(Vec::new()),
    }
}

#[derive(Debug, Deserialize)]
struct CatalogSale {
    #[serde(default)]
    cost: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct CatalogPrice {
    #[serde(default, deserialize_with = "null_default")]
    currency: String,
    #[serde(default, deserialize_with = "null_default")]
    cost: u64,
    #[serde(default)]
    sale: Option<CatalogSale>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogTopSale {
    #[serde(default)]
    cost: Option<u64>,
    #[serde(default)]
    currency: Option<String>,
    #[serde(default, deserialize_with = "null_default")]
    prices: Vec<CatalogPrice>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogChampionItem {
    #[serde(default, deserialize_with = "null_default")]
    item_id: i32,
    #[serde(default, deserialize_with = "null_default")]
    active: bool,
    #[serde(default, deserialize_with = "null_default")]
    name: String,
    #[serde(default, deserialize_with = "null_default")]
    tags: Vec<String>,
    #[serde(default, deserialize_with = "null_default")]
    owned: bool,
    #[serde(default, deserialize_with = "null_default")]
    prices: Vec<CatalogPrice>,
    #[serde(default)]
    sale: Option<CatalogTopSale>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LootItem {
    #[serde(default, deserialize_with = "null_default")]
    loot_id: String,
    #[allow(dead_code)]
    #[serde(default, deserialize_with = "null_default")]
    loot_name: String,
    #[serde(rename = "type", default, deserialize_with = "null_default")]
    loot_type: String,
    #[serde(default, deserialize_with = "null_default")]
    count: u32,
    #[serde(default, deserialize_with = "null_default")]
    disenchant_loot_name: String,
    #[serde(default, deserialize_with = "null_default")]
    disenchant_recipe_name: String,
    #[serde(default, deserialize_with = "null_default")]
    disenchant_status: String,
    #[serde(default, deserialize_with = "null_default")]
    disenchant_value: u64,
    #[serde(default, deserialize_with = "null_default")]
    item_status: String,
    #[serde(default, deserialize_with = "null_default")]
    localized_name: String,
    #[serde(default, deserialize_with = "null_default")]
    item_desc: String,
    #[serde(default, deserialize_with = "deserialize_loot_tags")]
    tags: Vec<String>,
    #[serde(default, deserialize_with = "null_default")]
    display_categories: String,
    #[serde(default, deserialize_with = "null_default")]
    redeemable_status: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LootContextMenuItem {
    #[serde(default, deserialize_with = "null_default")]
    action_type: String,
    #[allow(dead_code)]
    #[serde(default, deserialize_with = "null_default")]
    name: String,
    #[serde(default, deserialize_with = "null_default")]
    recipe_name: String,
    #[serde(default, deserialize_with = "null_default")]
    enabled: bool,
    #[serde(default, deserialize_with = "null_default")]
    essence_type: String,
    #[allow(dead_code)]
    #[serde(default, deserialize_with = "null_default")]
    essence_value: u64,
    #[serde(default, deserialize_with = "null_default")]
    required_others: String,
    #[serde(default, deserialize_with = "null_default")]
    required_others_count: u32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LootRecipeOutput {
    #[serde(default, deserialize_with = "null_default")]
    loot_name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LootRecipeSlot {
    #[serde(default, deserialize_with = "null_default")]
    loot_ids: Vec<String>,
    #[serde(default, deserialize_with = "null_default")]
    quantity: u32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LootRecipe {
    #[serde(default, deserialize_with = "null_default")]
    recipe_name: String,
    #[serde(rename = "type", default, deserialize_with = "null_default")]
    recipe_type: String,
    #[serde(default, deserialize_with = "null_default")]
    outputs: Vec<LootRecipeOutput>,
    #[serde(default, deserialize_with = "null_default")]
    slots: Vec<LootRecipeSlot>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct LootSummary {
    be_loot_count: usize,
    be_capsule_count: usize,
    be_shard_count: usize,
    be_perm_count: usize,
    be_expected_essence: u64,
    oe_loot_count: usize,
    oe_skin_shard_count: usize,
    oe_statstone_count: usize,
    oe_other_count: usize,
    oe_expected_essence: u64,
    oe_expected_essence_no_statstones: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LcuErrorKind {
    /// HTTP 401/403 或连接被拒（客户端退出/重启/凭据失效），应立即终止任务
    Disconnected,
    /// HTTP 429 / 5xx / 超时 / 临时连接失败 / RATE_LIMITED / TOO_MANY_REQUESTS / REQUEST_IN_PROGRESS
    Retryable,
    /// 业务拒绝或不可重试的 4xx
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LcuWriteError {
    kind: LcuErrorKind,
    status: Option<u16>,
    error_code: Option<String>,
    message: String,
    raw_detail: Option<String>,
}

impl LcuWriteError {
    fn log_detail(&self, rtt_ms: u128, attempts: usize) -> String {
        let status_part = self
            .status
            .map(|s| format!("HTTP {s}"))
            .unwrap_or_else(|| "网络错误".to_string());
        let code_part = self
            .error_code
            .as_deref()
            .filter(|c| !c.is_empty())
            .map(|c| format!(" [{c}]"))
            .unwrap_or_default();
        let raw_part = self
            .raw_detail
            .as_deref()
            .filter(|r| !r.is_empty() && *r != self.message)
            .map(|r| format!(" | 原始：{r}"))
            .unwrap_or_default();
        format!(
            "{status_part}{code_part}：{}{raw_part}（尝试 {attempts} 次，耗时 {rtt_ms}ms）",
            self.message
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PurchaseEvalOutcome {
    /// 明确成交（无错误且非空交易）
    Confirmed { use_rms: bool },
    /// 响应是 JSON 对象且明确包含 transactions: []，需结合钱包扣款核验
    EmptyTransactions { use_rms: bool },
    /// 已拥有该英雄，计入 skipped，不计失败、不触发熔断
    AlreadyOwned,
    /// 失败（含断连 / 可重试限流 / 业务拒单）
    Error(LcuWriteError),
}

fn config_path() -> PathBuf {
    crate::data_dir().join("lol_tools.json")
}

fn backup_config_path(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".bak");
    PathBuf::from(os)
}

fn corrupt_config_path(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".corrupt");
    PathBuf::from(os)
}

fn read_file_with_retry(path: &Path) -> std::io::Result<Vec<u8>> {
    const RETRY_DELAYS_MS: [u64; 5] = [30, 30, 30, 30, 30];
    let mut attempt = 0usize;
    loop {
        match fs::read(path) {
            Ok(bytes) => return Ok(bytes),
            Err(err) => {
                let is_transient = err.kind() == std::io::ErrorKind::PermissionDenied
                    || matches!(err.raw_os_error(), Some(5 | 32));
                if is_transient && attempt < RETRY_DELAYS_MS.len() {
                    std::thread::sleep(Duration::from_millis(RETRY_DELAYS_MS[attempt]));
                    attempt += 1;
                    continue;
                }
                return Err(err);
            }
        }
    }
}

fn parse_config_bytes(bytes: &[u8]) -> Result<LolToolsConfig, serde_json::Error> {
    let trimmed = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    serde_json::from_slice(trimmed)
}

#[derive(Debug)]
enum LoadConfigError {
    Io(String),
    Corrupt(String),
}

impl LoadConfigError {
    fn message(&self) -> &str {
        match self {
            Self::Io(s) | Self::Corrupt(s) => s,
        }
    }
}

fn load_config_checked(path: &Path) -> Result<LolToolsConfig, LoadConfigError> {
    let bak = backup_config_path(path);
    match read_file_with_retry(path) {
        Ok(bytes) => match parse_config_bytes(&bytes) {
            Ok(cfg) => Ok(cfg),
            Err(main_parse_err) => {
                if let Ok(bak_bytes) = read_file_with_retry(&bak) {
                    if let Ok(cfg) = parse_config_bytes(&bak_bytes) {
                        let _ = fs::copy(path, corrupt_config_path(path));
                        let _ = save_config_to(path, &cfg);
                        crate::log(
                            "lol",
                            "LOL 工具配置恢复",
                            "检测到配置损坏，已从热备自动恢复优先队列与配置",
                            true,
                        );
                        return Ok(cfg);
                    }
                }
                Err(LoadConfigError::Corrupt(format!(
                    "解析 LOL 工具配置失败：{main_parse_err}"
                )))
            }
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            match read_file_with_retry(&bak) {
                Ok(bak_bytes) => match parse_config_bytes(&bak_bytes) {
                    Ok(cfg) => {
                        let _ = save_config_to(path, &cfg);
                        crate::log(
                            "lol",
                            "LOL 工具配置恢复",
                            "主配置缺失，已从热备自动恢复优先队列与配置",
                            true,
                        );
                        Ok(cfg)
                    }
                    Err(bak_parse_err) => Err(LoadConfigError::Corrupt(format!(
                        "LOL 工具热备配置解析失败：{bak_parse_err}"
                    ))),
                },
                Err(bak_err) if bak_err.kind() == std::io::ErrorKind::NotFound => {
                    Ok(LolToolsConfig::default())
                }
                Err(bak_err) => Err(LoadConfigError::Io(format!(
                    "读取 LOL 工具热备配置失败：{bak_err}"
                ))),
            }
        }
        Err(main_io_err) => {
            if let Ok(bak_bytes) = read_file_with_retry(&bak) {
                if let Ok(cfg) = parse_config_bytes(&bak_bytes) {
                    let _ = save_config_to(path, &cfg);
                    crate::log(
                        "lol",
                        "LOL 工具配置恢复",
                        "主配置暂时不可读，已从热备自动恢复优先队列与配置",
                        true,
                    );
                    return Ok(cfg);
                }
            }
            Err(LoadConfigError::Io(format!(
                "读取 LOL 工具配置失败：{main_io_err}"
            )))
        }
    }
}

#[cfg(test)]
fn load_config_from(path: &Path) -> LolToolsConfig {
    load_config_checked(path).unwrap_or_default()
}

fn save_config_to(path: &Path, cfg: &LolToolsConfig) -> Result<(), String> {
    let bytes =
        serde_json::to_vec_pretty(cfg).map_err(|e| format!("序列化 LOL 工具配置失败：{e}"))?;
    crate::atomic_write(path, &bytes, true).map_err(|e| format!("保存 LOL 工具配置失败：{e}"))?;
    let bak = backup_config_path(path);
    if let Err(e) = crate::atomic_write(&bak, &bytes, true) {
        crate::log("lol", "LOL 工具热备配置写入失败", &e.to_string(), false);
    }
    Ok(())
}

fn load_config() -> LolToolsConfig {
    let _guard = lock_mutex(&CONFIG_LOCK);
    match load_config_checked(&config_path()) {
        Ok(cfg) => cfg,
        Err(e) => {
            crate::log("lol", "读取 LOL 工具配置失败", e.message(), false);
            LolToolsConfig::default()
        }
    }
}

fn update_config_at<F>(path: &Path, mutate: F) -> Result<LolToolsConfig, String>
where
    F: FnOnce(&mut LolToolsConfig),
{
    let _guard = lock_mutex(&CONFIG_LOCK);
    let mut cfg = match load_config_checked(path) {
        Ok(cfg) => cfg,
        Err(LoadConfigError::Io(err)) => {
            return Err(format!("配置暂不可读，已放弃覆写以保护原有队列：{err}"));
        }
        Err(LoadConfigError::Corrupt(err)) => {
            if path.exists() {
                fs::copy(path, corrupt_config_path(path))
                    .map_err(|e| format!("备份损坏配置失败，已放弃覆写：{e}"))?;
            }
            crate::log("lol", "LOL 工具配置异常并已备份", &err, false);
            LolToolsConfig::default()
        }
    };
    mutate(&mut cfg);
    save_config_to(path, &cfg)?;
    Ok(cfg)
}

/// 在 CONFIG_LOCK 内重新读盘并仅更新 `champions_cache`，绝不覆写并发修改的优先队列或策略开关。
/// 若主文件与热备均不可读或损坏，必须放弃写入，避免以空队列覆盖原有磁盘配置。
fn update_champions_cache_at(
    path: &Path,
    new_cache: Vec<CachedChampion>,
) -> Result<LolToolsConfig, String> {
    let _guard = lock_mutex(&CONFIG_LOCK);
    let mut cfg = load_config_checked(path).map_err(|e| e.message().to_string())?;
    if !new_cache.is_empty() && cfg.champions_cache != new_cache {
        cfg.champions_cache = new_cache;
        save_config_to(path, &cfg)?;
    }
    Ok(cfg)
}

fn normalize_priority_ids(ids: Vec<i32>) -> Vec<i32> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        if id > 0 && seen.insert(id) {
            out.push(id);
        }
    }
    out
}

pub fn parse_lcu_args(args: &[String]) -> Option<LcuCredentials> {
    let mut port: Option<u16> = None;
    let mut token: Option<String> = None;
    for arg in args {
        let trimmed = arg.trim().trim_matches('"').trim_matches('\'');
        if let Some(v) = trimmed.strip_prefix("--app-port=") {
            let clean = v.trim().trim_matches('"').trim_matches('\'');
            port = clean.parse::<u16>().ok();
        } else if let Some(v) = trimmed.strip_prefix("--remoting-auth-token=") {
            let clean = v.trim().trim_matches('"').trim_matches('\'');
            if !clean.is_empty() {
                token = Some(clean.to_string());
            }
        }
    }
    Some(LcuCredentials {
        port: port?,
        token: token?,
    })
}

fn parse_lockfile_entry(content: &str) -> Option<LockfileEntry> {
    let parts: Vec<&str> = content.trim().split(':').collect();
    if parts.len() < 5 {
        return None;
    }
    let pid = parts[1].trim().parse::<u32>().ok();
    let port = parts[2].trim().parse::<u16>().ok()?;
    let token = parts[3].trim();
    if token.is_empty() {
        return None;
    }
    Some(LockfileEntry {
        pid,
        creds: LcuCredentials {
            port,
            token: token.to_string(),
        },
    })
}

#[allow(dead_code)]
pub fn parse_lockfile(content: &str) -> Option<LcuCredentials> {
    parse_lockfile_entry(content).map(|e| e.creds)
}

fn is_lockfile_pid_alive(pid: Option<u32>, alive_pids: &HashSet<u32>) -> bool {
    match pid {
        Some(p) if p > 0 => alive_pids.contains(&p),
        _ => false,
    }
}

fn push_unique_path(list: &mut Vec<PathBuf>, seen: &mut HashSet<String>, path: PathBuf) {
    let key = path.to_string_lossy().to_ascii_lowercase();
    if !key.is_empty() && seen.insert(key) {
        list.push(path);
    }
}

fn collect_lockfile_candidates(exe_dirs: &[PathBuf], lol_root: Option<&Path>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    // ② 进程 exe 同级目录及其父目录的 LeagueClient 子目录
    for dir in exe_dirs {
        push_unique_path(&mut out, &mut seen, dir.join("lockfile"));
        push_unique_path(
            &mut out,
            &mut seen,
            dir.join("LeagueClient").join("lockfile"),
        );
        if let Some(parent) = dir.parent() {
            push_unique_path(
                &mut out,
                &mut seen,
                parent.join("LeagueClient").join("lockfile"),
            );
            push_unique_path(&mut out, &mut seen, parent.join("lockfile"));
        }
    }

    // ③ settings.lol_root（含自身、LeagueClient 子目录、父目录及父目录的 LeagueClient 子目录）
    if let Some(root) = lol_root {
        push_unique_path(
            &mut out,
            &mut seen,
            root.join("LeagueClient").join("lockfile"),
        );
        push_unique_path(&mut out, &mut seen, root.join("lockfile"));
        if let Some(parent) = root.parent() {
            push_unique_path(
                &mut out,
                &mut seen,
                parent.join("LeagueClient").join("lockfile"),
            );
            push_unique_path(&mut out, &mut seen, parent.join("lockfile"));
        }
    }

    // ④ 常见盘符默认安装路径
    for drive in ['C', 'D', 'E', 'F', 'G', 'H'] {
        push_unique_path(
            &mut out,
            &mut seen,
            PathBuf::from(format!(
                "{drive}:\\WeGameApps\\英雄联盟\\LeagueClient\\lockfile"
            )),
        );
        push_unique_path(
            &mut out,
            &mut seen,
            PathBuf::from(format!(
                "{drive}:\\Program Files\\腾讯游戏\\英雄联盟\\LeagueClient\\lockfile"
            )),
        );
        push_unique_path(
            &mut out,
            &mut seen,
            PathBuf::from(format!(
                "{drive}:\\Program Files (x86)\\腾讯游戏\\英雄联盟\\LeagueClient\\lockfile"
            )),
        );
        push_unique_path(
            &mut out,
            &mut seen,
            PathBuf::from(format!(
                "{drive}:\\腾讯游戏\\英雄联盟\\LeagueClient\\lockfile"
            )),
        );
        push_unique_path(
            &mut out,
            &mut seen,
            PathBuf::from(format!(
                "{drive}:\\Riot Games\\League of Legends\\lockfile"
            )),
        );
    }

    out
}

#[allow(dead_code)]
pub fn is_lol_client_running() -> bool {
    let mut sys = System::new_with_specifics(
        RefreshKind::new().with_processes(ProcessRefreshKind::new()),
    );
    sys.refresh_processes_specifics(ProcessRefreshKind::new());
    sys.processes()
        .values()
        .any(|p| p.name().eq_ignore_ascii_case("leagueclientux.exe"))
}

fn discover_lcu() -> Option<LcuCredentials> {
    let refresh = ProcessRefreshKind::new()
        .with_cmd(UpdateKind::Always)
        .with_exe(UpdateKind::Always);
    let mut sys = System::new_with_specifics(RefreshKind::new().with_processes(refresh));
    sys.refresh_processes_specifics(refresh);

    let mut alive_pids = HashSet::with_capacity(sys.processes().len());
    let mut exe_dirs: Vec<PathBuf> = Vec::new();

    for (pid, proc) in sys.processes() {
        alive_pids.insert(pid.as_u32());
        let name = proc.name();
        if name.eq_ignore_ascii_case("leagueclientux.exe") {
            // ① 优先从 LeagueClientUx.exe 命令行解析
            let args: Vec<String> = proc.cmd().iter().map(|s| s.to_string()).collect();
            if let Some(creds) = parse_lcu_args(&args) {
                return Some(creds);
            }
            if let Some(dir) = proc.exe().and_then(|p| p.parent()) {
                exe_dirs.push(dir.to_path_buf());
            }
        } else if name.eq_ignore_ascii_case("leagueclient.exe") {
            if let Some(dir) = proc.exe().and_then(|p| p.parent()) {
                exe_dirs.push(dir.to_path_buf());
            }
        }
    }

    // ②~④ 按顺序尝试 lockfile 并校验 PID 存活
    let settings = crate::load_settings();
    let lol_root_pb = settings.lol_root.as_deref().map(PathBuf::from);
    let candidates = collect_lockfile_candidates(&exe_dirs, lol_root_pb.as_deref());
    for cand in candidates {
        if let Ok(text) = fs::read_to_string(&cand) {
            if let Some(entry) = parse_lockfile_entry(&text) {
                if is_lockfile_pid_alive(entry.pid, &alive_pids) {
                    return Some(entry.creds);
                }
            }
        }
    }
    None
}

async fn discover_lcu_async() -> Option<LcuCredentials> {
    tokio::task::spawn_blocking(discover_lcu)
        .await
        .ok()
        .flatten()
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn is_retryable_error_code(code: &str) -> bool {
    let upper = code.trim().to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "RATE_LIMITED"
            | "TOO_MANY_REQUESTS"
            | "REQUEST_IN_PROGRESS"
            | "PURCHASE_IN_PROGRESS"
            | "SERVICE_UNAVAILABLE"
            | "GATEWAY_TIMEOUT"
            | "INTERNAL_SERVER_ERROR"
            | "TEMPORARILY_UNAVAILABLE"
    )
}

fn is_already_owned_code(code: &str) -> bool {
    let upper = code.trim().to_ascii_uppercase();
    matches!(upper.as_str(), "ALREADY_OWNED" | "ITEM_ALREADY_OWNED")
}

fn is_deterministic_loot_or_client_error(code: &str, msg: &str) -> bool {
    let msg_up = msg.trim().to_ascii_uppercase();
    let code_up = code.trim().to_ascii_uppercase();
    if [
        "CLIENT_ERROR",
        "INVALID_RECIPE",
        "LOOT_NOT_FOUND",
        "NOT_DISENCHANTABLE",
        "RECIPE_NOT_FOUND",
        "CANNOT_DISENCHANT",
    ]
    .iter()
    .any(|kw| msg_up.contains(kw))
    {
        return true;
    }
    matches!(
        code_up.as_str(),
        "CLIENT_ERROR"
            | "INVALID_RECIPE"
            | "LOOT_NOT_FOUND"
            | "NOT_DISENCHANTABLE"
            | "RECIPE_NOT_FOUND"
            | "CANNOT_DISENCHANT"
    )
}

fn translate_purchase_error(code: &str, fallback_msg: &str) -> String {
    let upper = code.trim().to_ascii_uppercase();
    let translated = match upper.as_str() {
        "INSUFFICIENT_FUNDS" | "NOT_ENOUGH_CURRENCY" | "INSUFFICIENT_BLUE_ESSENCE" => {
            "蓝精萃不足"
        }
        "ALREADY_OWNED" | "ITEM_ALREADY_OWNED" => "已拥有该英雄",
        "RATE_LIMITED" | "TOO_MANY_REQUESTS" => "商店请求过于频繁",
        "REQUEST_IN_PROGRESS" | "PURCHASE_IN_PROGRESS" => "上一笔订单仍在处理中",
        "PRICE_MISMATCH" | "INVALID_PRICE" | "CURRENCY_MISMATCH" => {
            "英雄价格已变动，请刷新后重试"
        }
        "ITEM_NOT_PURCHASABLE" | "NOT_PURCHASABLE" | "ITEM_UNAVAILABLE" => {
            "该英雄当前不可购买"
        }
        "SERVICE_UNAVAILABLE" | "STORE_UNAVAILABLE" | "TEMPORARILY_UNAVAILABLE" => {
            "商店服务暂不可用"
        }
        "UNAUTHORIZED" | "FORBIDDEN" => "LOL 客户端登录态已失效",
        _ => "",
    };
    if !translated.is_empty() {
        return translated.to_string();
    }
    let clean_msg = fallback_msg.trim();
    if !clean_msg.is_empty() && !code.trim().is_empty() {
        format!("{}（{}）", clean_msg, code.trim())
    } else if !clean_msg.is_empty() {
        clean_msg.to_string()
    } else if !code.trim().is_empty() {
        format!("商店返回错误（{}）", code.trim())
    } else {
        "商店请求被拒绝".to_string()
    }
}

fn classify_transport_error(is_timeout: bool, is_connect: bool, detail: &str) -> LcuWriteError {
    let lower = detail.to_ascii_lowercase();
    let refused = lower.contains("connection refused")
        || lower.contains("actively refused")
        || lower.contains("os error 10061")
        || lower.contains("积极拒绝");
    if refused {
        return LcuWriteError {
            kind: LcuErrorKind::Disconnected,
            status: None,
            error_code: Some("CONNECTION_REFUSED".into()),
            message: "LOL 客户端连接被拒绝（客户端可能已退出或重启）".into(),
            raw_detail: None,
        };
    }
    if is_timeout {
        return LcuWriteError {
            kind: LcuErrorKind::Retryable,
            status: None,
            error_code: Some("TIMEOUT".into()),
            message: "请求超时，商店响应过慢".into(),
            raw_detail: None,
        };
    }
    if is_connect {
        return LcuWriteError {
            kind: LcuErrorKind::Retryable,
            status: None,
            error_code: Some("CONNECT_ERROR".into()),
            message: "本地客户端连接波动".into(),
            raw_detail: None,
        };
    }
    LcuWriteError {
        kind: LcuErrorKind::Retryable,
        status: None,
        error_code: Some("NETWORK_ERROR".into()),
        message: "本地客户端通信中断".into(),
        raw_detail: None,
    }
}

fn classify_http_error(
    status: u16,
    error_code: Option<&str>,
    raw_msg: Option<&str>,
) -> LcuWriteError {
    if status == 401 || status == 403 {
        return LcuWriteError {
            kind: LcuErrorKind::Disconnected,
            status: Some(status),
            error_code: error_code.map(|s| s.to_string()),
            message: format!("LOL 客户端认证失效（HTTP {status}，请确认客户端已登录）"),
            raw_detail: None,
        };
    }
    let code_str = error_code.unwrap_or("").trim();
    let msg_str = raw_msg.unwrap_or("").trim();
    if is_deterministic_loot_or_client_error(code_str, msg_str) {
        return LcuWriteError {
            kind: LcuErrorKind::Rejected,
            status: Some(status),
            error_code: if code_str.is_empty() {
                None
            } else {
                Some(code_str.to_string())
            },
            message: "客户端拒绝了此次战利品操作（该项可能不可分解或背包状态未同步）".to_string(),
            raw_detail: if msg_str.is_empty() {
                None
            } else {
                Some(truncate_reason(msg_str, 180))
            },
        };
    }
    let retryable =
        status == 429 || (500..=599).contains(&status) || is_retryable_error_code(code_str);
    let translated = if !code_str.is_empty() {
        translate_purchase_error(code_str, msg_str)
    } else if status == 429 {
        "商店请求过于频繁（HTTP 429）".to_string()
    } else if (500..=599).contains(&status) {
        format!("商店或客户端服务繁忙（HTTP {status}）")
    } else if !msg_str.is_empty() {
        truncate_reason(msg_str, 80)
    } else {
        format!("请求失败（HTTP {status}）")
    };
    LcuWriteError {
        kind: if retryable {
            LcuErrorKind::Retryable
        } else {
            LcuErrorKind::Rejected
        },
        status: Some(status),
        error_code: if code_str.is_empty() {
            None
        } else {
            Some(code_str.to_string())
        },
        message: translated,
        raw_detail: None,
    }
}

fn extract_json_error_fields(val: &serde_json::Value) -> (Option<String>, Option<String>) {
    let code = val
        .get("errorCode")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let msg = val
        .get("message")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    (code, msg)
}

/// 严格评估 `/lol-purchase-widget/v2/purchaseItems` 响应体与 HTTP 状态码。
fn evaluate_purchase_response(status: u16, body: &str) -> PurchaseEvalOutcome {
    if status == 401 || status == 403 {
        return PurchaseEvalOutcome::Error(classify_http_error(status, None, None));
    }

    let parsed = serde_json::from_str::<serde_json::Value>(body).ok();
    if let Some(ref val) = parsed {
        // 1. 检查 validationErrors 非空数组
        if let Some(arr) = val.get("validationErrors").and_then(|v| v.as_array()) {
            if !arr.is_empty() {
                if arr.iter().all(|e| {
                    e.get("errorCode")
                        .and_then(|v| v.as_str())
                        .is_some_and(is_already_owned_code)
                }) {
                    return PurchaseEvalOutcome::AlreadyOwned;
                }
                let first = &arr[0];
                let (code, msg) = extract_json_error_fields(first);
                if code.as_deref().is_some_and(is_already_owned_code)
                    || msg
                        .as_deref()
                        .is_some_and(|m| m.to_ascii_uppercase().contains("ALREADY_OWNED"))
                {
                    return PurchaseEvalOutcome::AlreadyOwned;
                }
                let code_str = code.as_deref().unwrap_or("");
                let msg_str = msg.as_deref().unwrap_or("");
                let retryable = status == 429
                    || (500..=599).contains(&status)
                    || is_retryable_error_code(code_str);
                let message = translate_purchase_error(code_str, msg_str);
                return PurchaseEvalOutcome::Error(LcuWriteError {
                    kind: if retryable {
                        LcuErrorKind::Retryable
                    } else {
                        LcuErrorKind::Rejected
                    },
                    status: Some(status),
                    error_code: code,
                    message,
                    raw_detail: None,
                });
            }
        }

        // 2. 检查顶层 errorCode 与 message
        let (top_code, top_msg) = extract_json_error_fields(val);
        if top_code.as_deref().is_some_and(is_already_owned_code) {
            return PurchaseEvalOutcome::AlreadyOwned;
        }
        if top_code.is_some() {
            let code_str = top_code.as_deref().unwrap_or("");
            let msg_str = top_msg.as_deref().unwrap_or("");
            let retryable = status == 429
                || (500..=599).contains(&status)
                || is_retryable_error_code(code_str);
            let message = translate_purchase_error(code_str, msg_str);
            return PurchaseEvalOutcome::Error(LcuWriteError {
                kind: if retryable {
                    LcuErrorKind::Retryable
                } else {
                    LcuErrorKind::Rejected
                },
                status: Some(status),
                error_code: top_code,
                message,
                raw_detail: None,
            });
        }
        let has_non_empty_tx = val
            .get("transactions")
            .and_then(|v| v.as_array())
            .is_some_and(|a| !a.is_empty());
        if let Some(msg) = top_msg {
            if !has_non_empty_tx {
                let upper = msg.to_ascii_uppercase();
                if upper.contains("ALREADY_OWNED") {
                    return PurchaseEvalOutcome::AlreadyOwned;
                }
                let retryable = status == 429
                    || (500..=599).contains(&status)
                    || upper.contains("RATE_LIMIT")
                    || upper.contains("TOO_MANY_REQUESTS")
                    || upper.contains("REQUEST_IN_PROGRESS");
                return PurchaseEvalOutcome::Error(LcuWriteError {
                    kind: if retryable {
                        LcuErrorKind::Retryable
                    } else {
                        LcuErrorKind::Rejected
                    },
                    status: Some(status),
                    error_code: None,
                    message: translate_purchase_error("", &msg),
                    raw_detail: None,
                });
            }
        }
    }

    // 3. HTTP 非 2xx 兜底分类
    if !(200..300).contains(&status) {
        let trimmed = body.trim();
        let msg = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        };
        return PurchaseEvalOutcome::Error(classify_http_error(status, None, msg));
    }

    // 4. HTTP 2xx 且无错误字段：仅在 transactions 明确非空时直接确认成交，其余情况统一回查钱包确认
    if let Some(ref val) = parsed {
        let use_rms = val
            .get("useRMSConfirmation")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if let Some(tx) = val.get("transactions").and_then(|v| v.as_array()) {
            if !tx.is_empty() {
                return PurchaseEvalOutcome::Confirmed { use_rms };
            }
        }
        return PurchaseEvalOutcome::EmptyTransactions { use_rms };
    }

    PurchaseEvalOutcome::EmptyTransactions { use_rms: false }
}

/// 当响应明确为 `transactions: []` 时，通过钱包扣款核验确认是否成交。
fn verify_empty_transactions_deducted(
    before_be: u64,
    after_be: Option<u64>,
    expected_price: u64,
) -> bool {
    match after_be {
        Some(after) if expected_price > 0 => before_be.saturating_sub(after) >= expected_price,
        _ => false,
    }
}

fn evaluate_craft_http_response(status: u16, body: &str) -> Result<(), LcuWriteError> {
    if (200..300).contains(&status) {
        return Ok(());
    }
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(body) {
        let (code, msg) = extract_json_error_fields(&val);
        return Err(classify_http_error(
            status,
            code.as_deref(),
            msg.as_deref(),
        ));
    }
    let trimmed = body.trim();
    Err(classify_http_error(
        status,
        None,
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        },
    ))
}

/// AIMD 自适应购买节流器：顺畅时贴近高速节奏（220ms 起步），遇限流/慢响应秒级降速稳住后再平滑回升。
struct BuyPacer {
    floor: Duration,
    clean_streak: usize,
}

impl BuyPacer {
    fn new() -> Self {
        Self {
            floor: BUY_MIN_DELAY,
            clean_streak: 0,
        }
    }

    fn next_delay(&mut self, last_rtt: Duration, had_retry: bool, use_rms: bool) -> Duration {
        if had_retry {
            self.clean_streak = 0;
            self.floor = self
                .floor
                .saturating_mul(2)
                .max(Duration::from_millis(700))
                .min(BUY_MAX_DELAY);
        } else if last_rtt >= Duration::from_millis(1200) {
            self.clean_streak = 0;
            self.floor = self
                .floor
                .saturating_add(Duration::from_millis(250))
                .min(BUY_MAX_DELAY);
        } else {
            self.clean_streak += 1;
            if self.clean_streak >= 3 {
                self.clean_streak = 0;
                self.floor = self
                    .floor
                    .saturating_sub(Duration::from_millis(150))
                    .max(BUY_MIN_DELAY);
            }
        }
        let scaled_ms = ((last_rtt.as_millis() as f64) * 0.45).round() as u64;
        let mut delay = Duration::from_millis(scaled_ms).max(self.floor);
        if use_rms {
            delay = delay.max(BUY_RMS_MIN_DELAY);
        }
        delay.min(BUY_MAX_DELAY)
    }

    fn on_failure(&mut self) -> Duration {
        self.clean_streak = 0;
        self.floor = self
            .floor
            .saturating_add(Duration::from_millis(450))
            .max(Duration::from_millis(700))
            .min(BUY_MAX_DELAY);
        self.floor
    }
}

/// 写操作结束后回查真实钱包，若 LCU 异步延迟导致数值尚未变化则短间隔复查（最多 2 次）。
async fn settle_wallet_after_write(
    client: &LcuClient,
    is_be: bool,
    prev_value: Option<u64>,
    expect_change: bool,
) -> Option<u64> {
    let mut latest = if is_be {
        client.wallet_be_quick().await
    } else {
        client.wallet_oe_quick().await
    };
    if !expect_change {
        return latest;
    }
    let Some(prev) = prev_value else {
        return latest;
    };
    for _ in 0..WALLET_SETTLE_MAX_RETRIES {
        if let Some(val) = latest {
            if val != prev {
                break;
            }
        }
        if sleep_cancelable(WALLET_SETTLE_RETRY_DELAY).await {
            break;
        }
        let next = if is_be {
            client.wallet_be_quick().await
        } else {
            client.wallet_oe_quick().await
        };
        if next.is_some() {
            latest = next;
        }
    }
    latest
}

fn truncate_reason(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

fn push_failure_reason(reasons: &mut Vec<String>, reason: String) {
    if reasons.len() < MAX_FAILURE_REASONS {
        reasons.push(truncate_reason(&reason, 96));
    }
}

fn cache_lcu_creds(creds: &LcuCredentials) {
    *lock_mutex(&LCU_CREDS_CACHE) = Some((creds.clone(), Instant::now()));
    *lock_mutex(&LCU_OFFLINE_CACHE) = None;
}

fn clear_lcu_creds_cache() {
    *lock_mutex(&LCU_CREDS_CACHE) = None;
    *lock_mutex(&LCU_OFFLINE_CACHE) = None;
    lock_mutex(&DISENCHANT_CAPABILITY_CACHE).clear();
}

fn disenchant_cache_key(item: &LootItem) -> String {
    format!(
        "{}|{}|{}|{}|{}",
        item.loot_id.trim(),
        item.disenchant_status.trim(),
        item.item_status.trim(),
        item.redeemable_status.trim(),
        item.disenchant_recipe_name.trim()
    )
}

fn get_cached_disenchant_cap(item: &LootItem) -> Option<bool> {
    let key = disenchant_cache_key(item);
    let mut cache = lock_mutex(&DISENCHANT_CAPABILITY_CACHE);
    if let Some((at, allowed)) = cache.get(&key).copied() {
        if at.elapsed() < DISENCHANT_CACHE_TTL {
            return Some(allowed);
        }
        cache.remove(&key);
    }
    None
}

fn set_cached_disenchant_cap(item: &LootItem, allowed: bool) {
    let key = disenchant_cache_key(item);
    let mut cache = lock_mutex(&DISENCHANT_CAPABILITY_CACHE);
    if cache.len() >= 512 {
        cache.retain(|_, (at, _)| at.elapsed() < DISENCHANT_CACHE_TTL);
    }
    cache.insert(key, (Instant::now(), allowed));
}

fn mark_lcu_offline() {
    *lock_mutex(&LCU_OFFLINE_CACHE) = Some(Instant::now());
}

fn is_lcu_offline_cached() -> bool {
    let guard = lock_mutex(&LCU_OFFLINE_CACHE);
    guard
        .as_ref()
        .is_some_and(|at| at.elapsed() < LCU_OFFLINE_CACHE_TTL)
}

fn get_cached_lcu_creds() -> Option<LcuCredentials> {
    let guard = lock_mutex(&LCU_CREDS_CACHE);
    if let Some((creds, at)) = guard.as_ref() {
        if at.elapsed() < LCU_CREDS_CACHE_TTL {
            return Some(creds.clone());
        }
    }
    None
}

fn icon_inflight_lock(id: i32) -> Arc<tokio::sync::Mutex<()>> {
    let mut map = lock_mutex(&ICON_INFLIGHT);
    map.entry(id)
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
        .clone()
}

fn parse_icon_champion_id(path: &str) -> Option<i32> {
    let trimmed = path.strip_prefix('/')?;
    if trimmed.is_empty() || trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains("..")
    {
        return None;
    }
    let digits = trimmed.strip_suffix(".png").unwrap_or(trimmed);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let id = digits.parse::<i32>().ok()?;
    (id > 0).then_some(id)
}

fn is_valid_png(bytes: &[u8]) -> bool {
    const PNG_MAGIC: [u8; 8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
    bytes.len() >= PNG_MAGIC.len() && bytes[..PNG_MAGIC.len()] == PNG_MAGIC
}

fn champion_icon_cache_path(id: i32) -> PathBuf {
    crate::data_dir()
        .join("champion-icons")
        .join(format!("{id}.png"))
}

struct LcuClient {
    read_http: reqwest::Client,
    write_http: reqwest::Client,
    base: String,
    auth: String,
}

impl LcuClient {
    async fn connect_async() -> Result<Self, String> {
        let _discover = LCU_DISCOVER_LOCK.lock().await;
        let creds = discover_lcu_async().await;
        match creds {
            Some(c) => {
                cache_lcu_creds(&c);
                Self::from_creds(c)
            }
            None => {
                mark_lcu_offline();
                Err("未检测到已登录的 LOL 客户端（LeagueClientUx.exe）".to_string())
            }
        }
    }

    async fn connect_cached_async() -> Result<Self, String> {
        if let Some(creds) = get_cached_lcu_creds() {
            return Self::from_creds(creds);
        }
        if is_lcu_offline_cached() {
            return Err("未检测到已登录的 LOL 客户端（LeagueClientUx.exe）".to_string());
        }
        let _discover = LCU_DISCOVER_LOCK.lock().await;
        if let Some(creds) = get_cached_lcu_creds() {
            return Self::from_creds(creds);
        }
        if is_lcu_offline_cached() {
            return Err("未检测到已登录的 LOL 客户端（LeagueClientUx.exe）".to_string());
        }
        match discover_lcu_async().await {
            Some(c) => {
                cache_lcu_creds(&c);
                Self::from_creds(c)
            }
            None => {
                mark_lcu_offline();
                Err("未检测到已登录的 LOL 客户端（LeagueClientUx.exe）".to_string())
            }
        }
    }

    async fn champion_icon_bytes_once(&self, id: i32) -> Result<Option<Vec<u8>>, bool> {
        let url = format!("{}/lol-game-data/assets/v1/champion-icons/{id}.png", self.base);
        let resp = match self
            .read_http
            .get(url)
            .header("Authorization", &self.auth)
            .send()
            .await
        {
            Ok(r) => r,
            Err(_) => {
                clear_lcu_creds_cache();
                return Err(true);
            }
        };
        let status = resp.status();
        if status.as_u16() == 401 || status.as_u16() == 403 {
            clear_lcu_creds_cache();
            return Err(true);
        }
        if !status.is_success() {
            return Ok(None);
        }
        let bytes = match resp.bytes().await {
            Ok(b) => b.to_vec(),
            Err(_) => return Ok(None),
        };
        Ok(is_valid_png(&bytes).then_some(bytes))
    }

    fn from_creds(creds: LcuCredentials) -> Result<Self, String> {
        let read_http = LCU_READ_HTTP.as_ref().map_err(|e| e.clone())?.clone();
        let write_http = LCU_WRITE_HTTP.as_ref().map_err(|e| e.clone())?.clone();
        let auth = format!(
            "Basic {}",
            base64_encode(format!("riot:{}", creds.token).as_bytes())
        );
        Ok(Self {
            read_http,
            write_http,
            base: format!("https://127.0.0.1:{}", creds.port),
            auth,
        })
    }

    async fn get_json<T: for<'de> Deserialize<'de>>(&self, path: &str) -> Result<T, String> {
        let resp = self
            .read_http
            .get(format!("{}{}", self.base, path))
            .header("Authorization", &self.auth)
            .send()
            .await
            .map_err(|e| format!("请求 LCU 失败（{path}）：{e}"))?;
        let status = resp.status();
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("读取 LCU 响应失败（{path}）：{e}"))?;
        if !status.is_success() {
            let body = String::from_utf8_lossy(&bytes);
            return Err(format!(
                "LCU 返回 HTTP {}（{path}）：{}",
                status.as_u16(),
                body.trim()
            ));
        }
        serde_json::from_slice(&bytes).map_err(|e| format!("解析 LCU 数据失败（{path}）：{e}"))
    }

    /// 写入请求统一使用独立短连接客户端并附带 `Connection: close`，彻底杜绝 LCU keep-alive 半关闭僵死。
    async fn post_write_raw<B: Serialize + ?Sized>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<(u16, String, Duration), LcuWriteError> {
        let payload = serde_json::to_vec(body).map_err(|e| LcuWriteError {
            kind: LcuErrorKind::Rejected,
            status: None,
            error_code: Some("SERIALIZE_ERROR".into()),
            message: format!("序列化请求失败：{e}"),
            raw_detail: None,
        })?;
        let start = Instant::now();
        let resp = self
            .write_http
            .post(format!("{}{}", self.base, path))
            .header("Authorization", &self.auth)
            .header("Content-Type", "application/json")
            .header("Connection", "close")
            .body(payload)
            .send()
            .await
            .map_err(|e| {
                classify_transport_error(e.is_timeout(), e.is_connect(), &e.to_string())
            })?;
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        Ok((status, text, start.elapsed()))
    }

    async fn wallet_be(&self) -> Result<u64, String> {
        let v: serde_json::Value = self
            .get_json("/lol-inventory/v1/wallet/lol_blue_essence")
            .await?;
        v.get("lol_blue_essence")
            .and_then(|n| n.as_u64())
            .ok_or_else(|| "无法读取蓝色精萃余额".to_string())
    }

    async fn wallet_oe(&self) -> Result<u64, String> {
        let v: serde_json::Value = self
            .get_json("/lol-inventory/v1/wallet/lol_orange_essence")
            .await?;
        v.get("lol_orange_essence")
            .and_then(|n| n.as_u64())
            .ok_or_else(|| "无法读取橙色精萃余额".to_string())
    }

    async fn wallet_be_quick(&self) -> Option<u64> {
        if TASK_CANCEL.load(Ordering::SeqCst) {
            return None;
        }
        tokio::select! {
            biased;
            _ = wait_cancelled() => None,
            res = tokio::time::timeout(FINAL_WALLET_TIMEOUT, self.wallet_be()) => {
                res.ok().and_then(|r| r.ok())
            }
        }
    }

    async fn wallet_oe_quick(&self) -> Option<u64> {
        if TASK_CANCEL.load(Ordering::SeqCst) {
            return None;
        }
        tokio::select! {
            biased;
            _ = wait_cancelled() => None,
            res = tokio::time::timeout(FINAL_WALLET_TIMEOUT, self.wallet_oe()) => {
                res.ok().and_then(|r| r.ok())
            }
        }
    }

    async fn catalog_champions(&self) -> Result<Vec<ChampionEntry>, String> {
        let items: Vec<CatalogChampionItem> =
            self.get_json("/lol-catalog/v1/items/CHAMPION").await?;
        Ok(parse_catalog_champions(items))
    }

    async fn player_loot(&self) -> Result<Vec<LootItem>, String> {
        self.get_json("/lol-loot/v1/player-loot").await
    }

    async fn loot_recipes(&self, loot_id: &str) -> Result<Vec<LootRecipe>, String> {
        self.get_json(&format!("/lol-loot/v1/recipes/initial-item/{loot_id}"))
            .await
    }

    async fn loot_context_menu(&self, loot_id: &str) -> Result<Vec<LootContextMenuItem>, String> {
        self.get_json(&format!("/lol-loot/v1/player-loot/{loot_id}/context-menu"))
            .await
    }

    async fn refresh_player_loot_force(&self) -> Result<(), String> {
        match self
            .post_write_raw("/lol-loot/v1/refresh?force=true", &serde_json::json!({}))
            .await
        {
            Ok((status, body, _)) => {
                if (200..300).contains(&status) {
                    Ok(())
                } else {
                    Err(format!(
                        "强制刷新战利品失败（HTTP {status}）：{}",
                        truncate_reason(body.trim(), 80)
                    ))
                }
            }
            Err(e) => Err(e.message),
        }
    }

    /// 强制仅使用蓝色精萃（currencyType = "IP"）购买单个英雄，绝不触碰点券（RP）。
    async fn buy_champion_be_once(
        &self,
        champ: &ChampionEntry,
    ) -> (PurchaseEvalOutcome, Duration) {
        let payload = serde_json::json!({
            "items": [{
                "itemKey": {
                    "itemId": champ.id,
                    "inventoryType": "CHAMPION",
                    "subInventoryType": ""
                },
                "quantity": 1,
                "source": "cdp",
                "purchaseCurrencyInfo": {
                    "currencyType": "IP",
                    "price": champ.be_price,
                    "originalPrice": champ.original_price,
                    "purchasable": true
                }
            }]
        });
        let start = Instant::now();
        match self
            .post_write_raw("/lol-purchase-widget/v2/purchaseItems", &payload)
            .await
        {
            Ok((status, body, rtt)) => (evaluate_purchase_response(status, &body), rtt),
            Err(err) => (PurchaseEvalOutcome::Error(err), start.elapsed()),
        }
    }

    async fn craft_loot_once(
        &self,
        recipe_name: &str,
        loot_id: &str,
        repeat: u32,
    ) -> (Result<(), LcuWriteError>, Duration) {
        let path = format!("/lol-loot/v1/recipes/{recipe_name}/craft?repeat={repeat}");
        let body = vec![loot_id];
        let start = Instant::now();
        match self.post_write_raw(&path, &body).await {
            Ok((status, text, rtt)) => (evaluate_craft_http_response(status, &text), rtt),
            Err(err) => (Err(err), start.elapsed()),
        }
    }
}

fn parse_catalog_champions(items: Vec<CatalogChampionItem>) -> Vec<ChampionEntry> {
    let mut out = Vec::new();
    for item in items {
        if !item.active || item.item_id <= 0 {
            continue;
        }
        let Some(ip) = item.prices.iter().find(|p| p.currency == "IP" && p.cost > 0) else {
            continue;
        };
        let price_sale = ip
            .sale
            .as_ref()
            .and_then(|s| s.cost)
            .filter(|&c| c > 0);
        let top_sale = item.sale.as_ref().and_then(|s| {
            let from_prices = s
                .prices
                .iter()
                .find(|p| p.currency.eq_ignore_ascii_case("IP") && p.cost > 0)
                .map(|p| p.cost);
            if from_prices.is_some() {
                return from_prices;
            }
            let currency_ok = s
                .currency
                .as_deref()
                .map(|c| c.is_empty() || c.eq_ignore_ascii_case("IP"))
                .unwrap_or(true);
            if currency_ok {
                s.cost.filter(|&c| c > 0)
            } else {
                None
            }
        });
        let effective = match (price_sale, top_sale) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => ip.cost,
        };
        out.push(ChampionEntry {
            id: item.item_id,
            name: item.name,
            tags: item.tags,
            be_price: effective,
            original_price: ip.cost,
            owned: item.owned,
        });
    }
    out.sort_by(|a, b| a.be_price.cmp(&b.be_price).then_with(|| a.id.cmp(&b.id)));
    out
}

fn has_tag(tags: &[String], target: &str) -> bool {
    tags.iter()
        .any(|t| t.split(',').any(|p| p.trim().eq_ignore_ascii_case(target)))
}

fn has_valid_loot_id(item: &LootItem) -> bool {
    !item.loot_id.trim().is_empty()
}

/// 严格白名单识别“英雄胶囊 / 升级英雄魔法引擎”，绝不误开皮肤宝箱、神秘图标、海克斯宝箱或活动法球。
fn is_champion_capsule(item: &LootItem) -> bool {
    if item.count == 0
        || !has_valid_loot_id(item)
        || !item.loot_type.eq_ignore_ascii_case("CHEST")
    {
        return false;
    }
    // 明确已知的英雄胶囊 / 荣耀英雄胶囊 ID
    const KNOWN_CHAMPION_CAPSULE_IDS: &[&str] = &[
        "CHEST_128", // 英雄魔法引擎 / Champion Capsule
        "CHEST_129", // 荣耀英雄魔法引擎 / Glorious Champion Capsule
        "CHEST_224", // 英雄魔法引擎
        "CHEST_225", // 荣耀英雄魔法引擎
        "CHEST_401", // 升级英雄胶囊
        "CHEST_402", // 升级荣耀英雄胶囊
    ];
    let id_trimmed = item.loot_id.trim();
    if KNOWN_CHAMPION_CAPSULE_IDS
        .iter()
        .any(|id| id_trimmed.eq_ignore_ascii_case(id))
    {
        return true;
    }

    let id_upper = id_trimmed.to_ascii_uppercase();
    let forbidden_id_tokens = [
        "SKIN",
        "HEXTECH",
        "MASTERWORK",
        "ORB",
        "ICON",
        "WARD",
        "EMOTE",
        "ETERNAL",
        "STATSTONE",
        "KEY",
        "MYTHIC",
        "PRESTIGE",
        "HONOR",
    ];
    if id_upper.contains("CHAMPION_CAPSULE")
        && !forbidden_id_tokens.iter().any(|kw| id_upper.contains(kw))
    {
        return true;
    }

    let cat_upper = item.display_categories.trim().to_ascii_uppercase();
    if matches!(
        cat_upper.as_str(),
        "SKIN" | "WARDSKIN" | "SUMMONERICON" | "EMOTE" | "ETERNALS"
    ) {
        return false;
    }

    let text = format!("{} {}", item.localized_name, item.item_desc);
    let lower = text.to_lowercase();
    let forbidden = [
        "皮肤",
        "图标",
        "守卫",
        "表情",
        "法球",
        "海克斯",
        "杰作",
        "至臻",
        "神话",
        "荣誉",
        "skin",
        "icon",
        "ward",
        "emote",
        "orb",
        "hextech",
        "masterwork",
        "eternal",
        "honor",
        "永恒星碑",
    ];
    if forbidden.iter().any(|kw| lower.contains(kw)) {
        return false;
    }
    let allowed = [
        "英雄魔法引擎",
        "荣耀英雄魔法引擎",
        "英雄胶囊",
        "荣耀英雄胶囊",
        "champion capsule",
        "glorious champion capsule",
    ];
    allowed.iter().any(|kw| lower.contains(kw))
}

fn can_disenchant_common(item: &LootItem) -> bool {
    if item.count == 0 || item.disenchant_value == 0 || !has_valid_loot_id(item) {
        return false;
    }
    let ds = item.disenchant_status.trim().to_ascii_uppercase();
    if !ds.is_empty()
        && (ds == "NONE"
            || ds.contains("CANNOT")
            || ds.contains("DISABLED")
            || ds.contains("LOCKED")
            || ds.contains("NOT_"))
    {
        return false;
    }
    if has_tag(&item.tags, "nodisenchant") {
        return false;
    }
    if (item.loot_type.eq_ignore_ascii_case("SUMMONERICON")
        || item
            .loot_id
            .trim()
            .to_ascii_uppercase()
            .starts_with("SUMMONERICON_"))
        && has_tag(&item.tags, "champie")
    {
        return false;
    }
    if (item.loot_type.eq_ignore_ascii_case("EMOTE")
        || item
            .loot_id
            .trim()
            .to_ascii_uppercase()
            .starts_with("EMOTE_"))
        && has_tag(&item.tags, "norerolloutput")
    {
        return false;
    }
    true
}

fn is_statstone_shard(item: &LootItem) -> bool {
    item.loot_type.eq_ignore_ascii_case("STATSTONE_SHARD")
        || item
            .loot_id
            .trim()
            .to_ascii_uppercase()
            .starts_with("STATSTONE_SHARD_")
        || item.display_categories.eq_ignore_ascii_case("ETERNALS")
}

fn is_be_disenchantable(item: &LootItem) -> bool {
    can_disenchant_common(item) && item.disenchant_loot_name == "CURRENCY_champion"
}

fn is_oe_disenchantable(item: &LootItem) -> bool {
    can_disenchant_common(item) && item.disenchant_loot_name == "CURRENCY_cosmetic"
}

fn is_oe_disenchantable_with_opts(item: &LootItem, skip_statstones: bool) -> bool {
    is_oe_disenchantable(item) && !(skip_statstones && is_statstone_shard(item))
}

fn summarize_loot_filtered(loot: &[LootItem], blocked_keys: &HashSet<String>) -> LootSummary {
    let mut s = LootSummary::default();
    for item in loot {
        let count = item.count as usize;
        if is_champion_capsule(item) {
            s.be_capsule_count += count;
        }
        let blocked = blocked_keys.contains(&disenchant_cache_key(item));
        if !blocked && is_be_disenchantable(item) {
            s.be_loot_count += count;
            s.be_expected_essence += item.disenchant_value.saturating_mul(item.count as u64);
            let lt = item.loot_type.to_ascii_uppercase();
            if lt == "CHAMPION_RENTAL" || lt.contains("SHARD") || lt.contains("RENTAL") {
                s.be_shard_count += count;
            } else if lt == "CHAMPION" || lt.contains("CHAMPION") {
                s.be_perm_count += count;
            }
        }
        if !blocked && is_oe_disenchantable(item) {
            let val = item.disenchant_value.saturating_mul(item.count as u64);
            s.oe_loot_count += count;
            s.oe_expected_essence += val;
            if is_statstone_shard(item) {
                s.oe_statstone_count += count;
            } else {
                s.oe_expected_essence_no_statstones += val;
                if item.loot_type.eq_ignore_ascii_case("SKIN_RENTAL") {
                    s.oe_skin_shard_count += count;
                } else {
                    s.oe_other_count += count;
                }
            }
        }
    }
    s
}

#[cfg(test)]
fn summarize_loot(loot: &[LootItem]) -> LootSummary {
    summarize_loot_filtered(loot, &HashSet::new())
}

#[derive(Debug, Clone)]
struct PurchasePlan {
    to_buy: Vec<ChampionEntry>,
    estimated_cost: u64,
    estimated_remaining: u64,
    stopped_by_priority: Option<ChampionEntry>,
    unowned_candidate_count: usize,
    min_candidate_price: Option<u64>,
}

/// 按策略规划预算内可负担候选队列，确保 `total` 真实对应预计购买总数。
fn plan_affordable_champions(
    champions: &[ChampionEntry],
    priority_ids: &[i32],
    fill_cheapest: bool,
    stop_on_unaffordable_priority: bool,
    budget_be: u64,
) -> PurchasePlan {
    let by_id: HashMap<i32, &ChampionEntry> = champions.iter().map(|c| (c.id, c)).collect();
    let mut seen_priority = HashSet::new();
    let mut picked = HashSet::new();
    let mut to_buy = Vec::new();
    let mut remaining = budget_be;
    let mut estimated_cost = 0u64;
    let mut stopped_by_priority = None;
    let mut unowned_candidate_count = 0usize;
    let mut min_candidate_price: Option<u64> = None;

    for &id in priority_ids {
        let Some(&champ) = by_id.get(&id) else {
            continue;
        };
        if champ.owned || !seen_priority.insert(id) {
            continue;
        }
        unowned_candidate_count += 1;
        min_candidate_price = Some(
            min_candidate_price
                .map(|m| m.min(champ.be_price))
                .unwrap_or(champ.be_price),
        );
        if champ.be_price <= remaining {
            remaining -= champ.be_price;
            estimated_cost += champ.be_price;
            picked.insert(id);
            to_buy.push(champ.clone());
        } else if stop_on_unaffordable_priority {
            stopped_by_priority = Some(champ.clone());
            break;
        }
    }

    if stopped_by_priority.is_none() && fill_cheapest {
        let mut rest: Vec<ChampionEntry> = champions
            .iter()
            .filter(|c| !c.owned && !seen_priority.contains(&c.id) && !picked.contains(&c.id))
            .cloned()
            .collect();
        rest.sort_by(|a, b| a.be_price.cmp(&b.be_price).then_with(|| a.id.cmp(&b.id)));
        unowned_candidate_count += rest.len();
        if let Some(first) = rest.first() {
            min_candidate_price = Some(
                min_candidate_price
                    .map(|m| m.min(first.be_price))
                    .unwrap_or(first.be_price),
            );
        }
        for champ in rest {
            if champ.be_price <= remaining {
                remaining -= champ.be_price;
                estimated_cost += champ.be_price;
                picked.insert(champ.id);
                to_buy.push(champ);
            } else {
                break;
            }
        }
    }

    PurchasePlan {
        to_buy,
        estimated_cost,
        estimated_remaining: remaining,
        stopped_by_priority,
        unowned_candidate_count,
        min_candidate_price,
    }
}

#[cfg(test)]
fn plan_champion_candidates(
    champions: &[ChampionEntry],
    priority_ids: &[i32],
    fill_cheapest: bool,
) -> Vec<ChampionEntry> {
    plan_affordable_champions(champions, priority_ids, fill_cheapest, false, u64::MAX).to_buy
}

fn is_single_item_disenchant_recipe(r: &LootRecipe, loot_id: &str) -> bool {
    if r.recipe_name.trim().is_empty() {
        return false;
    }
    if r.slots.is_empty() {
        return true;
    }
    if r.slots.len() != 1 {
        return false;
    }
    let slot = &r.slots[0];
    if slot.quantity > 1 {
        return false;
    }
    slot.loot_ids.is_empty()
        || slot
            .loot_ids
            .iter()
            .any(|id| id.eq_ignore_ascii_case(loot_id))
}

fn select_disenchant_recipe(
    recipes: &[LootRecipe],
    target_currency: &str,
    loot_id: &str,
    fallback_type: &str,
    allow_type_fallback: bool,
) -> Option<String> {
    if let Some(r) = recipes.iter().find(|r| {
        r.recipe_type.eq_ignore_ascii_case("DISENCHANT")
            && is_single_item_disenchant_recipe(r, loot_id)
            && r.outputs
                .iter()
                .any(|o| o.loot_name.eq_ignore_ascii_case(target_currency))
    }) {
        return Some(r.recipe_name.clone());
    }
    if let Some(r) = recipes.iter().find(|r| {
        r.recipe_type.eq_ignore_ascii_case("DISENCHANT")
            && is_single_item_disenchant_recipe(r, loot_id)
    }) {
        return Some(r.recipe_name.clone());
    }
    if let Some(r) = recipes.iter().find(|r| {
        r.recipe_name.to_ascii_uppercase().contains("DISENCHANT")
            && is_single_item_disenchant_recipe(r, loot_id)
    }) {
        return Some(r.recipe_name.clone());
    }
    if allow_type_fallback {
        let clean_type = fallback_type.trim();
        if !clean_type.is_empty() {
            if clean_type.eq_ignore_ascii_case("STATSTONE_SHARD") {
                return Some("STATSTONE_SHARD_DISENCHANT".to_string());
            }
            return Some(format!("{clean_type}_disenchant"));
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DisenchantResolution {
    Ready {
        primary: String,
        fallbacks: Vec<String>,
    },
    NotDisenchantable(String),
}

fn is_disenchant_menu_item(entry: &LootContextMenuItem) -> bool {
    entry.action_type.eq_ignore_ascii_case("DISENCHANT")
        || entry.recipe_name.to_ascii_uppercase().contains("DISENCHANT")
}

fn menu_item_needs_no_extras(entry: &LootContextMenuItem) -> bool {
    entry.required_others.trim().is_empty() && entry.required_others_count == 0
}

fn push_unique_recipe(list: &mut Vec<String>, primary: &str, candidate: &str) {
    let trimmed = candidate.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case(primary)
        || list.iter().any(|existing| existing.eq_ignore_ascii_case(trimmed))
    {
        return;
    }
    list.push(trimmed.to_string());
}

fn resolve_disenchant_plan(
    item: &LootItem,
    target_currency: &str,
    menu: Option<&[LootContextMenuItem]>,
    recipes: Option<&[LootRecipe]>,
) -> DisenchantResolution {
    let direct = resolve_direct_disenchant_recipe(item);
    let recipe_choice = recipes.and_then(|rs| {
        select_disenchant_recipe(rs, target_currency, &item.loot_id, &item.loot_type, false)
    });

    if let Some(entries) = menu {
        if !entries.is_empty() {
            let disenchant_entries: Vec<&LootContextMenuItem> = entries
                .iter()
                .filter(|e| is_disenchant_menu_item(e) && menu_item_needs_no_extras(e))
                .collect();
            if disenchant_entries.is_empty() {
                return DisenchantResolution::NotDisenchantable("该战利品不支持分解".to_string());
            }
            let preferred = disenchant_entries
                .iter()
                .copied()
                .find(|e| {
                    e.enabled
                        && !e.recipe_name.trim().is_empty()
                        && (e.essence_type.trim().is_empty()
                            || e.essence_type.eq_ignore_ascii_case(target_currency))
                })
                .or_else(|| {
                    disenchant_entries
                        .iter()
                        .copied()
                        .find(|e| e.enabled && !e.recipe_name.trim().is_empty())
                });
            if let Some(chosen) = preferred {
                let primary = chosen.recipe_name.trim().to_string();
                let mut fallbacks = Vec::new();
                if let Some(ref rc) = recipe_choice {
                    push_unique_recipe(&mut fallbacks, &primary, rc);
                }
                if let Some(ref d) = direct {
                    push_unique_recipe(&mut fallbacks, &primary, d);
                }
                return DisenchantResolution::Ready { primary, fallbacks };
            }
            return DisenchantResolution::NotDisenchantable(
                "客户端右键菜单中该战利品的分解选项处于禁用状态".to_string(),
            );
        }
    }

    if let Some(rs) = recipes {
        if let Some(primary) =
            select_disenchant_recipe(rs, target_currency, &item.loot_id, &item.loot_type, false)
        {
            let mut fallbacks = Vec::new();
            if let Some(ref d) = direct {
                push_unique_recipe(&mut fallbacks, &primary, d);
            }
            return DisenchantResolution::Ready { primary, fallbacks };
        }
        return DisenchantResolution::NotDisenchantable(
            "未查询到该战利品的可用分解配方".to_string(),
        );
    }

    // 仅当 context-menu 与 recipes 均因接口失败不可用时，才退回直填/类型兜底
    if let Some(primary) = direct {
        let mut fallbacks = Vec::new();
        if let Some(fb) =
            select_disenchant_recipe(&[], target_currency, &item.loot_id, &item.loot_type, true)
        {
            push_unique_recipe(&mut fallbacks, &primary, &fb);
        }
        return DisenchantResolution::Ready { primary, fallbacks };
    }
    if let Some(primary) =
        select_disenchant_recipe(&[], target_currency, &item.loot_id, &item.loot_type, true)
    {
        return DisenchantResolution::Ready {
            primary,
            fallbacks: Vec::new(),
        };
    }
    DisenchantResolution::NotDisenchantable("无可用分解配方".to_string())
}

fn item_diag_context(item: &LootItem, recipe: &str) -> String {
    format!(
        "lootId={} type={} count={} recipe={} disenchantStatus={} itemStatus={} redeemableStatus={}",
        item.loot_id.trim(),
        item.loot_type.trim(),
        item.count,
        recipe.trim(),
        item.disenchant_status.trim(),
        item.item_status.trim(),
        item.redeemable_status.trim()
    )
}

async fn resolve_disenchant_plan_live(
    client: &LcuClient,
    item: &LootItem,
    target_currency: &str,
    force_fetch_recipes: bool,
) -> Option<DisenchantResolution> {
    let menu = run_cancelable(client.loot_context_menu(&item.loot_id)).await?;
    let menu_ok = menu.ok();
    let menu_has_enabled = menu_ok.as_deref().is_some_and(|entries| {
        entries.iter().any(|e| {
            is_disenchant_menu_item(e)
                && menu_item_needs_no_extras(e)
                && e.enabled
                && !e.recipe_name.trim().is_empty()
        })
    });
    let menu_is_definitive = menu_ok.as_deref().is_some_and(|entries| !entries.is_empty());

    let recipes_ok = if force_fetch_recipes || (!menu_has_enabled && !menu_is_definitive) {
        let recipes = run_cancelable(client.loot_recipes(&item.loot_id)).await?;
        recipes.ok()
    } else {
        None
    };

    Some(resolve_disenchant_plan(
        item,
        target_currency,
        menu_ok.as_deref(),
        recipes_ok.as_deref(),
    ))
}

async fn probe_blocked_disenchant_keys(client: &LcuClient, loot: &[LootItem]) -> HashSet<String> {
    let mut blocked_keys = HashSet::new();
    let mut seen_ids = HashSet::new();
    let mut to_probe: Vec<(LootItem, &'static str)> = Vec::new();
    for item in loot {
        let target_currency = if is_be_disenchantable(item) {
            "CURRENCY_champion"
        } else if is_oe_disenchantable(item) {
            "CURRENCY_cosmetic"
        } else {
            continue;
        };
        if let Some(allowed) = get_cached_disenchant_cap(item) {
            if !allowed {
                blocked_keys.insert(disenchant_cache_key(item));
            }
            continue;
        }
        let id_key = item.loot_id.trim().to_ascii_lowercase();
        if seen_ids.insert(id_key) && to_probe.len() < 8 {
            to_probe.push((item.clone(), target_currency));
        }
    }
    for (item, currency) in to_probe {
        let menu = client.loot_context_menu(&item.loot_id).await.ok();
        let menu_non_empty = menu.as_deref().is_some_and(|entries| !entries.is_empty());
        let recipes = if menu_non_empty {
            None
        } else {
            client.loot_recipes(&item.loot_id).await.ok()
        };
        // 双接口均失败时不写入缓存，避免瞬时网络抖动误屏蔽可分解项
        if menu.is_none() && recipes.is_none() {
            continue;
        }
        let plan = resolve_disenchant_plan(&item, currency, menu.as_deref(), recipes.as_deref());
        let allowed = matches!(plan, DisenchantResolution::Ready { .. });
        set_cached_disenchant_cap(&item, allowed);
        if !allowed {
            blocked_keys.insert(disenchant_cache_key(&item));
        }
    }
    blocked_keys
}

fn resolve_direct_disenchant_recipe(item: &LootItem) -> Option<String> {
    let direct = item.disenchant_recipe_name.trim();
    if !direct.is_empty() {
        return Some(direct.to_string());
    }
    None
}

fn is_key_related_id(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower.contains("material_key") || lower.contains("_key") || lower == "key"
}

fn recipe_matches_keyless_open(r: &LootRecipe, loot_id: &str) -> bool {
    if r.recipe_name.trim().is_empty() || is_key_related_id(&r.recipe_name) {
        return false;
    }
    if r.slots.len() != 1 {
        return false;
    }
    let slot = &r.slots[0];
    if slot.quantity > 1 {
        return false;
    }
    if slot.loot_ids.iter().any(|id| is_key_related_id(id)) {
        return false;
    }
    slot.loot_ids.is_empty()
        || slot
            .loot_ids
            .iter()
            .any(|id| id.eq_ignore_ascii_case(loot_id))
}

fn select_keyless_open_recipe(recipes: &[LootRecipe], loot_id: &str) -> Option<String> {
    // 优先匹配 OPEN，其次兼容 FORGE；严守单槽、quantity <= 1 且不含钥匙槽
    for expected_type in ["OPEN", "FORGE"] {
        if let Some(r) = recipes.iter().find(|r| {
            r.recipe_type.eq_ignore_ascii_case(expected_type)
                && recipe_matches_keyless_open(r, loot_id)
        }) {
            return Some(r.recipe_name.clone());
        }
    }
    None
}

fn publish_progress(app: &AppHandle, mut progress: LolToolProgress) {
    // 严格在 TASK_STATE 锁内更新状态并发射事件，杜绝停止态/终态乱序到达前端
    let mut st = lock_mutex(&TASK_STATE);
    if st.active_run_id != Some(progress.run_id) {
        return;
    }
    if !progress.finished && TASK_CANCEL.load(Ordering::SeqCst) {
        progress.stopping = true;
    }
    if progress.finished {
        st.active_run_id = None;
        st.current = None;
    } else if progress.running {
        st.current = Some(progress.clone());
    } else {
        st.active_run_id = None;
        st.current = None;
    }
    let _ = app.emit("lol-tools-progress", &progress);
}

struct TaskGuard {
    app: AppHandle,
    task: String,
    run_id: u64,
    finished_emitted: AtomicBool,
    error_reason: Mutex<Option<String>>,
}

impl TaskGuard {
    fn set_error(&self, err: &str) {
        *lock_mutex(&self.error_reason) = Some(err.to_string());
    }

    fn emit_final(&self, progress: &LolToolProgress) {
        self.finished_emitted.store(true, Ordering::SeqCst);
        publish_progress(&self.app, progress.clone());
    }
}

impl Drop for TaskGuard {
    fn drop(&mut self) {
        let was_cancelled = TASK_CANCEL.load(Ordering::SeqCst);
        let err_msg = lock_mutex(&self.error_reason).take();
        {
            let mut st = lock_mutex(&TASK_STATE);
            let prev = st.current.take();
            if !self.finished_emitted.load(Ordering::SeqCst)
                && st.active_run_id == Some(self.run_id)
            {
                let mut final_prog = prev.unwrap_or_else(|| {
                    LolToolProgress::new(&self.task, self.run_id, "done", "任务已中止")
                });
                final_prog.running = false;
                final_prog.finished = true;
                final_prog.stopping = false;
                final_prog.cancelled = was_cancelled;
                final_prog.phase = "done".to_string();
                final_prog.retry_in_secs = None;
                final_prog.current_item = None;
                if let Some(err) = err_msg {
                    final_prog.message = err.clone();
                    push_failure_reason(&mut final_prog.failure_reasons, err);
                } else if was_cancelled {
                    final_prog.message = "已手动停止任务".to_string();
                } else if final_prog.message.is_empty() {
                    final_prog.message = "任务异常中止".to_string();
                }
                let _ = self.app.emit("lol-tools-progress", &final_prog);
            }
            if st.active_run_id == Some(self.run_id) {
                st.active_run_id = None;
                st.app = None;
            }
        }
        // 最后释放任务运行标志，保证旧任务终态一定先于新任务开始
        TASK_RUNNING.store(false, Ordering::SeqCst);
    }
}

fn begin_task(app: &AppHandle, task: &str) -> Result<TaskGuard, String> {
    if TASK_RUNNING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("已有 LOL 自动化任务正在运行，请等待完成或先点击停止".to_string());
    }
    TASK_CANCEL.store(false, Ordering::SeqCst);
    let run_id = TASK_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let initial = LolToolProgress::new(task, run_id, "connecting", "正在连接 LOL 客户端…");
    {
        let mut st = lock_mutex(&TASK_STATE);
        st.active_run_id = Some(run_id);
        st.current = Some(initial.clone());
        st.app = Some(app.clone());
        let _ = app.emit("lol-tools-progress", &initial);
    }
    Ok(TaskGuard {
        app: app.clone(),
        task: task.to_string(),
        run_id,
        finished_emitted: AtomicBool::new(false),
        error_reason: Mutex::new(None),
    })
}

async fn wait_cancelled() {
    loop {
        let mut notified = pin!(TASK_CANCEL_NOTIFY.notified());
        notified.as_mut().enable();
        if TASK_CANCEL.load(Ordering::SeqCst) {
            return;
        }
        notified.await;
    }
}

async fn sleep_cancelable(dur: Duration) -> bool {
    if TASK_CANCEL.load(Ordering::SeqCst) {
        return true;
    }
    if dur.is_zero() {
        return false;
    }
    tokio::select! {
        biased;
        _ = wait_cancelled() => true,
        _ = tokio::time::sleep(dur) => TASK_CANCEL.load(Ordering::SeqCst),
    }
}

async fn run_cancelable<F, T>(fut: F) -> Option<T>
where
    F: std::future::Future<Output = T>,
{
    if TASK_CANCEL.load(Ordering::SeqCst) {
        return None;
    }
    tokio::select! {
        biased;
        _ = wait_cancelled() => None,
        res = fut => Some(res),
    }
}

/// 按秒倒计时退避，期间每秒推送 `phase: "waiting_retry", retry_in_secs: Some(sec)`，全程响应取消。
async fn wait_retry_countdown(
    app: &AppHandle,
    base_progress: &LolToolProgress,
    secs: u64,
    item_label: &str,
    reason: &str,
    retry_index: usize,
    max_retries: usize,
) -> bool {
    for remaining in (1..=secs).rev() {
        if TASK_CANCEL.load(Ordering::SeqCst) {
            return true;
        }
        let mut p = base_progress.clone();
        p.phase = "waiting_retry".to_string();
        p.retry_in_secs = Some(remaining);
        p.current_item = Some(item_label.to_string());
        p.message = format!(
            "{reason}，{remaining}s 后重试 {item_label}（第 {retry_index}/{max_retries} 次）…"
        );
        publish_progress(app, p);
        if sleep_cancelable(Duration::from_secs(1)).await {
            return true;
        }
    }
    TASK_CANCEL.load(Ordering::SeqCst)
}

#[tauri::command]
pub async fn lol_tools_get_config() -> Result<LolToolsConfig, String> {
    tokio::task::spawn_blocking(load_config)
        .await
        .map_err(|e| format!("读取 LOL 工具配置线程异常：{e}"))
}

#[tauri::command]
pub async fn lol_tools_snapshot() -> Result<LolToolsSnapshot, String> {
    let cfg = tokio::task::spawn_blocking(load_config)
        .await
        .unwrap_or_else(|_| load_config());
    let running_task = lock_mutex(&TASK_STATE).current.clone();
    let offline_snapshot = |cfg: LolToolsConfig, running_task: Option<LolToolProgress>| {
        let champions = cfg
            .champions_cache
            .iter()
            .map(|c| ChampionEntry {
                id: c.id,
                name: c.name.clone(),
                tags: c.tags.clone(),
                be_price: c.be_price,
                original_price: c.be_price,
                owned: false,
            })
            .collect();
        LolToolsSnapshot {
            client_connected: false,
            client_state: "disconnected".to_string(),
            client_error: Some("未检测到运行中的 LOL 客户端".to_string()),
            blue_essence: None,
            orange_essence: None,
            champions,
            priority_champions: cfg.priority_champions,
            fill_cheapest_after_priority: cfg.fill_cheapest_after_priority,
            stop_on_unaffordable_priority: cfg.stop_on_unaffordable_priority,
            be_loot_count: 0,
            be_capsule_count: 0,
            be_shard_count: 0,
            be_perm_count: 0,
            be_expected_essence: 0,
            oe_loot_count: 0,
            oe_skin_shard_count: 0,
            oe_statstone_count: 0,
            oe_other_count: 0,
            oe_expected_essence: 0,
            oe_expected_essence_no_statstones: 0,
            running_task,
        }
    };

    let Ok(mut client) = LcuClient::connect_cached_async().await else {
        return Ok(offline_snapshot(cfg, running_task));
    };

    let (mut be_res, mut oe_res, mut catalog_res, mut loot_res) = tokio::join!(
        client.wallet_be(),
        client.wallet_oe(),
        client.catalog_champions(),
        client.player_loot(),
    );

    // 缓存凭据可能因客户端重启/退出失效，回退一次完整重新发现重试
    if be_res.is_err() && oe_res.is_err() && catalog_res.is_err() && loot_res.is_err() {
        clear_lcu_creds_cache();
        match LcuClient::connect_async().await {
            Ok(fresh_client) => {
                client = fresh_client;
                let pair = tokio::join!(
                    client.wallet_be(),
                    client.wallet_oe(),
                    client.catalog_champions(),
                    client.player_loot(),
                );
                be_res = pair.0;
                oe_res = pair.1;
                catalog_res = pair.2;
                loot_res = pair.3;
            }
            Err(_) => {
                return Ok(offline_snapshot(cfg, running_task));
            }
        }
    }

    let blue_essence = be_res.ok();
    let orange_essence = oe_res.ok();

    let (champions, client_error, latest_cfg) = match catalog_res {
        Ok(list) => {
            let new_cache: Vec<CachedChampion> = list
                .iter()
                .map(|c| CachedChampion {
                    id: c.id,
                    name: c.name.clone(),
                    tags: c.tags.clone(),
                    be_price: c.be_price,
                })
                .collect();
            let updated_cfg = if new_cache != cfg.champions_cache {
                tokio::task::spawn_blocking(move || {
                    update_champions_cache_at(&config_path(), new_cache)
                        .unwrap_or_else(|_| load_config())
                })
                .await
                .unwrap_or_else(|_| load_config())
            } else {
                tokio::task::spawn_blocking(load_config)
                    .await
                    .unwrap_or(cfg)
            };
            (list, None, updated_cfg)
        }
        Err(e) => {
            let latest = tokio::task::spawn_blocking(load_config)
                .await
                .unwrap_or_else(|_| load_config());
            let fallback = latest
                .champions_cache
                .iter()
                .map(|c| ChampionEntry {
                    id: c.id,
                    name: c.name.clone(),
                    tags: c.tags.clone(),
                    be_price: c.be_price,
                    original_price: c.be_price,
                    owned: false,
                })
                .collect();
            (fallback, Some(e), latest)
        }
    };

    let summary = match loot_res {
        Ok(loot) => {
            let blocked_keys = probe_blocked_disenchant_keys(&client, &loot).await;
            summarize_loot_filtered(&loot, &blocked_keys)
        }
        Err(_) => LootSummary::default(),
    };

    let ready = blue_essence.is_some() && client_error.is_none();
    let client_state = if ready { "ready" } else { "launching" }.to_string();
    let final_error = if !ready {
        client_error.or_else(|| {
            Some("LOL 客户端正在启动或尚未进入大厅，进入大厅后将自动同步".to_string())
        })
    } else {
        None
    };

    Ok(LolToolsSnapshot {
        client_connected: ready,
        client_state,
        client_error: final_error,
        blue_essence,
        orange_essence,
        champions,
        priority_champions: latest_cfg.priority_champions,
        fill_cheapest_after_priority: latest_cfg.fill_cheapest_after_priority,
        stop_on_unaffordable_priority: latest_cfg.stop_on_unaffordable_priority,
        be_loot_count: summary.be_loot_count,
        be_capsule_count: summary.be_capsule_count,
        be_shard_count: summary.be_shard_count,
        be_perm_count: summary.be_perm_count,
        be_expected_essence: summary.be_expected_essence,
        oe_loot_count: summary.oe_loot_count,
        oe_skin_shard_count: summary.oe_skin_shard_count,
        oe_statstone_count: summary.oe_statstone_count,
        oe_other_count: summary.oe_other_count,
        oe_expected_essence: summary.oe_expected_essence,
        oe_expected_essence_no_statstones: summary.oe_expected_essence_no_statstones,
        running_task,
    })
}

#[tauri::command]
pub async fn lol_tools_save_config(
    priority_champions: Vec<i32>,
    fill_cheapest_after_priority: bool,
    stop_on_unaffordable_priority: Option<bool>,
) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        update_config_at(&config_path(), |cfg| {
            cfg.priority_champions = normalize_priority_ids(priority_champions);
            cfg.fill_cheapest_after_priority = fill_cheapest_after_priority;
            if let Some(stop_flag) = stop_on_unaffordable_priority {
                cfg.stop_on_unaffordable_priority = stop_flag;
            }
        })?;
        Ok(())
    })
    .await
    .map_err(|e| format!("保存 LOL 工具配置线程异常：{e}"))?
}

#[tauri::command]
pub fn lol_tools_stop() -> Result<(), String> {
    if TASK_RUNNING.load(Ordering::SeqCst) {
        TASK_CANCEL.store(true, Ordering::SeqCst);
        TASK_CANCEL_NOTIFY.notify_waiters();
        // 在同一 TASK_STATE 锁内发出 stopping 态，杜绝释放锁后晚于终态事件发射导致前端锁死
        let mut st = lock_mutex(&TASK_STATE);
        if st.active_run_id.is_some() {
            if let Some(ref mut prog) = st.current {
                if prog.running && !prog.stopping {
                    prog.stopping = true;
                    prog.retry_in_secs = None;
                    prog.message = "正在停止任务…".to_string();
                    let snapshot = prog.clone();
                    if let Some(ref app) = st.app {
                        let _ = app.emit("lol-tools-progress", &snapshot);
                    }
                }
            }
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn lol_tools_buy_champions(app: AppHandle) -> Result<LolToolProgress, String> {
    let guard = begin_task(&app, "buy_champions")?;
    let run_id = guard.run_id;
    let cfg = tokio::task::spawn_blocking(load_config)
        .await
        .unwrap_or_else(|_| load_config());

    let client = match run_cancelable(LcuClient::connect_async()).await {
        Some(Ok(c)) => c,
        Some(Err(e)) => {
            guard.set_error(&e);
            return Err(e);
        }
        None => {
            let mut res = LolToolProgress::new("buy_champions", run_id, "done", "已手动停止任务");
            res.running = false;
            res.finished = true;
            res.cancelled = true;
            guard.emit_final(&res);
            return Ok(res);
        }
    };

    let (be_res, champ_res) = match run_cancelable(async {
        tokio::join!(client.wallet_be(), client.catalog_champions())
    })
    .await
    {
        Some(pair) => pair,
        None => {
            let mut res = LolToolProgress::new("buy_champions", run_id, "done", "已手动停止任务");
            res.running = false;
            res.finished = true;
            res.cancelled = true;
            guard.emit_final(&res);
            return Ok(res);
        }
    };

    let mut current_be = match be_res {
        Ok(v) => v,
        Err(e) => {
            guard.set_error(&e);
            return Err(e);
        }
    };
    let initial_be = current_be;
    let champions = match champ_res {
        Ok(list) => list,
        Err(e) => {
            guard.set_error(&e);
            return Err(e);
        }
    };

    let priority_set: HashSet<i32> = cfg.priority_champions.iter().copied().collect();
    let plan = plan_affordable_champions(
        &champions,
        &cfg.priority_champions,
        cfg.fill_cheapest_after_priority,
        cfg.stop_on_unaffordable_priority,
        current_be,
    );

    let mut queue = plan.to_buy;
    let mut total = queue.len();
    let mut owned_override_ids: HashSet<i32> = HashSet::new();
    let mut attempted_ids: HashSet<i32> = HashSet::new();
    let mut effective_stopped_by = plan.stopped_by_priority.clone();
    let mut idx = 0usize;
    let mut done = 0usize;
    let mut succeeded = 0usize;
    let mut failed = 0usize;
    let mut skipped = 0usize;
    let mut spent_be = 0u64;
    let mut bought_names: Vec<String> = Vec::new();
    let mut failure_reasons: Vec<String> = Vec::new();
    let mut consecutive_bought = 0usize;
    let mut consecutive_failures = 0usize;
    let mut pacer = BuyPacer::new();
    let mut cancelled = false;
    let mut abort_reason: Option<String> = None;
    let mut circuit_broken_reason: Option<String> = None;
    let mut runtime_stopped_by_priority: Option<ChampionEntry> = None;

    if total > 0 {
        let mut start_prog = LolToolProgress::new(
            "buy_champions",
            run_id,
            "buying",
            format!(
                "开始购买英雄：预计购入 {total} 个（约耗 {} 蓝精萃，预计余 {}）",
                plan.estimated_cost, plan.estimated_remaining
            ),
        );
        start_prog.total = total;
        start_prog.remaining_essence = Some(current_be);
        publish_progress(&app, start_prog);
    }

    while idx < queue.len() {
        let champ = queue[idx].clone();
        idx += 1;
        if TASK_CANCEL.load(Ordering::SeqCst) {
            cancelled = true;
            break;
        }
        if champ.be_price > current_be {
            if cfg.stop_on_unaffordable_priority && priority_set.contains(&champ.id) {
                runtime_stopped_by_priority = Some(champ);
                break;
            }
            done += 1;
            skipped += 1;
            continue;
        }
        attempted_ids.insert(champ.id);

        done += 1;
        let mut step_prog = LolToolProgress::new(
            "buy_champions",
            run_id,
            "buying",
            format!("正在购买 {}（{} 蓝精萃）…", champ.name, champ.be_price),
        );
        step_prog.done = done;
        step_prog.total = total;
        step_prog.succeeded = succeeded;
        step_prog.failed = failed;
        step_prog.skipped = skipped;
        step_prog.essence_delta = -(spent_be as i64);
        step_prog.current_item = Some(champ.name.clone());
        step_prog.remaining_essence = Some(current_be);
        step_prog.failure_reasons = failure_reasons.clone();
        publish_progress(&app, step_prog.clone());

        // 带指数退避重试（2s -> 4s，最多重试 2 次，共尝试 3 次）
        let mut attempt = 0usize;
        let max_retries = RETRY_BACKOFF_SECS.len();
        let mut final_outcome: Option<(PurchaseEvalOutcome, Duration, usize)> = None;

        loop {
            let attempt_num = attempt + 1;
            let Some((outcome, rtt)) = run_cancelable(client.buy_champion_be_once(&champ)).await
            else {
                // 单笔在途写请求取消时不强算失败，回退当前计数并秒退
                done = done.saturating_sub(1);
                cancelled = true;
                break;
            };

            match outcome {
                PurchaseEvalOutcome::Error(ref err)
                    if err.kind == LcuErrorKind::Retryable && attempt < max_retries =>
                {
                    let backoff_secs = RETRY_BACKOFF_SECS[attempt];
                    crate::log(
                        "lol",
                        &format!("购买英雄重试：{}", champ.name),
                        &err.log_detail(rtt.as_millis(), attempt_num),
                        false,
                    );
                    if wait_retry_countdown(
                        &app,
                        &step_prog,
                        backoff_secs,
                        &champ.name,
                        &err.message,
                        attempt + 1,
                        max_retries,
                    )
                    .await
                    {
                        done = done.saturating_sub(1);
                        cancelled = true;
                        break;
                    }
                    attempt += 1;
                }
                other => {
                    final_outcome = Some((other, rtt, attempt_num));
                    break;
                }
            }
        }

        if cancelled {
            break;
        }

        let Some((outcome, last_rtt, attempts_used)) = final_outcome else {
            break;
        };

        let mut purchase_succeeded = false;
        let mut wallet_already_synced = false;
        let mut use_rms_hint = false;
        let mut fail_err: Option<LcuWriteError> = None;

        match outcome {
            PurchaseEvalOutcome::Confirmed { use_rms } => {
                purchase_succeeded = true;
                use_rms_hint = use_rms;
            }
            PurchaseEvalOutcome::EmptyTransactions { use_rms } => {
                use_rms_hint = use_rms;
                if use_rms && sleep_cancelable(Duration::from_millis(250)).await {
                    done = done.saturating_sub(1);
                    cancelled = true;
                    break;
                }
                let mut actual_be = client.wallet_be_quick().await;
                if TASK_CANCEL.load(Ordering::SeqCst) {
                    done = done.saturating_sub(1);
                    cancelled = true;
                    break;
                }
                if !verify_empty_transactions_deducted(current_be, actual_be, champ.be_price) {
                    let retry_wait = if use_rms { 400 } else { 250 };
                    if sleep_cancelable(Duration::from_millis(retry_wait)).await {
                        done = done.saturating_sub(1);
                        cancelled = true;
                        break;
                    }
                    actual_be = client.wallet_be_quick().await;
                    if TASK_CANCEL.load(Ordering::SeqCst) {
                        done = done.saturating_sub(1);
                        cancelled = true;
                        break;
                    }
                }
                if verify_empty_transactions_deducted(current_be, actual_be, champ.be_price) {
                    purchase_succeeded = true;
                    if let Some(after) = actual_be {
                        current_be = after;
                        wallet_already_synced = true;
                    }
                } else {
                    if let Some(after) = actual_be {
                        current_be = after;
                    }
                    fail_err = Some(LcuWriteError {
                        kind: LcuErrorKind::Rejected,
                        status: Some(200),
                        error_code: Some("EMPTY_TRANSACTIONS".into()),
                        message: "商店返回空交易且钱包未扣款".into(),
                        raw_detail: None,
                    });
                }
            }
            PurchaseEvalOutcome::AlreadyOwned => {
                skipped += 1;
                owned_override_ids.insert(champ.id);
                crate::log(
                    "lol",
                    &format!("跳过已拥有英雄：{}", champ.name),
                    &format!("商店返回 ALREADY_OWNED，耗时 {}ms", last_rtt.as_millis()),
                    true,
                );
                // 未扣款：动态重算剩余优先与补齐候选，避免静态规划因旧状态截断后续可购英雄
                if effective_stopped_by.is_some() {
                    let remaining_champs: Vec<ChampionEntry> = champions
                        .iter()
                        .filter(|c| !attempted_ids.contains(&c.id) && !owned_override_ids.contains(&c.id))
                        .cloned()
                        .collect();
                    let next_plan = plan_affordable_champions(
                        &remaining_champs,
                        &cfg.priority_champions,
                        cfg.fill_cheapest_after_priority,
                        cfg.stop_on_unaffordable_priority,
                        current_be,
                    );
                    effective_stopped_by = next_plan.stopped_by_priority;
                    for extra in next_plan.to_buy {
                        if !queue.iter().any(|q| q.id == extra.id) {
                            queue.push(extra);
                        }
                    }
                    total = queue.len();
                }
            }
            PurchaseEvalOutcome::Error(err) => {
                fail_err = Some(err);
            }
        }

        if purchase_succeeded {
            succeeded += 1;
            consecutive_bought += 1;
            consecutive_failures = 0;
            spent_be += champ.be_price;
            if !wallet_already_synced {
                current_be = current_be.saturating_sub(champ.be_price);
            }
            bought_names.push(champ.name.clone());

            let has_more = idx < queue.len();
            if has_more {
                let mut done_prog = step_prog.clone();
                done_prog.succeeded = succeeded;
                done_prog.essence_delta = -(spent_be as i64);
                done_prog.remaining_essence = Some(current_be);
                done_prog.message = format!(
                    "已购入 {}（已购 {succeeded}/{total}，剩余 {current_be} 蓝精萃）",
                    champ.name
                );
                publish_progress(&app, done_prog);

                let delay = pacer.next_delay(last_rtt, attempts_used > 1, use_rms_hint);
                if sleep_cancelable(delay).await {
                    cancelled = true;
                    break;
                }

                if consecutive_bought % BUY_SETTLE_EVERY == 0 {
                    let mut settle_prog = LolToolProgress::new(
                        "buy_champions",
                        run_id,
                        "settling",
                        "为避免商店限流，短暂休整…",
                    );
                    settle_prog.done = done;
                    settle_prog.total = total;
                    settle_prog.succeeded = succeeded;
                    settle_prog.failed = failed;
                    settle_prog.skipped = skipped;
                    settle_prog.essence_delta = -(spent_be as i64);
                    settle_prog.remaining_essence = Some(current_be);
                    settle_prog.failure_reasons = failure_reasons.clone();
                    publish_progress(&app, settle_prog);

                    if sleep_cancelable(BUY_SETTLE_DELAY).await {
                        cancelled = true;
                        break;
                    }
                }
            }
        } else if let Some(err) = fail_err {
            failed += 1;
            consecutive_bought = 0;
            consecutive_failures += 1;
            push_failure_reason(
                &mut failure_reasons,
                format!("{}：{}", champ.name, err.message),
            );
            crate::log(
                "lol",
                &format!("购买英雄失败：{}", champ.name),
                &err.log_detail(last_rtt.as_millis(), attempts_used),
                false,
            );

            if err.kind == LcuErrorKind::Disconnected {
                clear_lcu_creds_cache();
                abort_reason = Some(err.message);
                break;
            }
            if consecutive_failures >= BUY_MAX_CONSECUTIVE_FAILURES {
                circuit_broken_reason = Some(err.message);
                break;
            }

            if let Some(actual) = client.wallet_be_quick().await {
                current_be = actual;
            }
            if TASK_CANCEL.load(Ordering::SeqCst) {
                cancelled = true;
                break;
            }
            let fail_delay = pacer.on_failure();
            if idx < queue.len() && sleep_cancelable(fail_delay).await {
                cancelled = true;
                break;
            }
        } else if idx < queue.len() && sleep_cancelable(Duration::from_millis(200)).await {
            cancelled = true;
            break;
        }
    }

    let final_be = if cancelled || abort_reason.is_some() {
        current_be
    } else {
        settle_wallet_after_write(&client, true, Some(initial_be), succeeded > 0)
            .await
            .unwrap_or(current_be)
    };

    let skip_part = if skipped > 0 {
        format!("，跳过 {skipped} 个")
    } else {
        String::new()
    };

    let verified_blocked = runtime_stopped_by_priority
        .or(effective_stopped_by)
        .filter(|b| final_be < b.be_price);

    let summary = if cancelled {
        format!(
            "已手动停止：购入 {succeeded} 个{skip_part}，失败 {failed} 个，消耗 {spent_be} 蓝精萃，剩余 {final_be}"
        )
    } else if let Some(ref reason) = abort_reason {
        format!(
            "连接异常中止（{reason}）：已购入 {succeeded} 个{skip_part}，失败 {failed} 个，消耗 {spent_be} 蓝精萃，剩余 {final_be}"
        )
    } else if let Some(ref reason) = circuit_broken_reason {
        format!(
            "连续 {consecutive_failures} 个英雄购买失败（最近原因：{reason}），已自动熔断暂停：已购入 {succeeded} 个{skip_part}，失败 {failed} 个，消耗 {spent_be} 蓝精萃，剩余 {final_be}"
        )
    } else if succeeded == 0 && failed == 0 && skipped == 0 {
        if cfg.priority_champions.is_empty() && !cfg.fill_cheapest_after_priority {
            "优先队列为空且未开启低价补齐，请先添加英雄或开启补齐开关".to_string()
        } else if plan.unowned_candidate_count == 0 {
            "所有候选英雄均已拥有，无需购买".to_string()
        } else if let Some(ref blocked) = verified_blocked {
            format!(
                "优先英雄「{}」需 {} 蓝精萃，当前仅余 {final_be}（已开启遇买不起优先英雄时停止，未消耗预算）",
                blocked.name, blocked.be_price
            )
        } else if let Some(min_price) = plan.min_candidate_price {
            format!("当前蓝精萃 {final_be} 不足购买最便宜的候选英雄（需 {min_price} 蓝精萃）")
        } else {
            format!("无可购买英雄（当前蓝精萃 {final_be}）")
        }
    } else if let Some(ref blocked) = verified_blocked {
        format!(
            "购买完成（遇优先英雄「{}」余额不足已停止，需 {} 蓝精萃）：购入 {succeeded} 个{skip_part}，失败 {failed} 个，消耗 {spent_be} 蓝精萃，剩余 {final_be}",
            blocked.name, blocked.be_price
        )
    } else {
        format!(
            "购买完成：购入 {succeeded} 个{skip_part}，失败 {failed} 个，消耗 {spent_be} 蓝精萃，剩余 {final_be}"
        )
    };

    let log_detail = if bought_names.is_empty() {
        summary.clone()
    } else {
        format!("{summary}；已购：{}", bought_names.join("、"))
    };
    crate::log(
        "lol",
        "自动买英雄",
        &log_detail,
        failed == 0 && abort_reason.is_none() && circuit_broken_reason.is_none(),
    );

    let mut result = LolToolProgress::new("buy_champions", run_id, "done", summary);
    result.running = false;
    result.done = done;
    result.total = total;
    result.succeeded = succeeded;
    result.failed = failed;
    result.skipped = skipped;
    result.essence_delta = -(spent_be as i64);
    result.finished = true;
    result.cancelled = cancelled;
    result.remaining_essence = Some(final_be);
    result.failure_reasons = failure_reasons;
    guard.emit_final(&result);
    Ok(result)
}

struct DisenchantStats {
    done: usize,
    total: usize,
    succeeded: usize,
    skipped: usize,
    failed: usize,
    gained: u64,
    cancelled: bool,
    abort_reason: Option<String>,
    failure_reasons: Vec<String>,
}

fn build_disenchant_summary(
    essence_name: &str,
    empty_msg: &str,
    opened_capsules: usize,
    succeeded: usize,
    skipped: usize,
    skipped_statstones: usize,
    failed: usize,
    delta_label: &str,
    bal_suffix: &str,
    cancelled: bool,
    abort_reason: Option<&str>,
) -> String {
    let other_skipped = skipped.saturating_sub(skipped_statstones);
    let mut parts: Vec<String> = Vec::new();
    if opened_capsules > 0 {
        parts.push(format!("开启胶囊 {opened_capsules} 个"));
    }
    if succeeded > 0 {
        parts.push(format!("分解 {succeeded} 件"));
    }
    if opened_capsules > 0 || succeeded > 0 {
        parts.push(format!("{delta_label} {essence_name}"));
    }
    if failed > 0 {
        parts.push(format!("失败 {failed}"));
    }
    if other_skipped > 0 {
        parts.push(format!("跳过 {other_skipped} 件不可分解/已失效项"));
    }
    if skipped_statstones > 0 {
        parts.push(format!("已跳过 {skipped_statstones} 件永恒星碑碎片"));
    }

    if cancelled {
        if parts.is_empty() {
            format!("已手动停止任务{bal_suffix}")
        } else {
            format!("已手动停止：{}{bal_suffix}", parts.join("，"))
        }
    } else if let Some(reason) = abort_reason {
        if parts.is_empty() {
            format!("连接异常中止（{reason}）{bal_suffix}")
        } else {
            format!("连接异常中止（{reason}）：{}{bal_suffix}", parts.join("，"))
        }
    } else if opened_capsules == 0 && succeeded == 0 && failed > 0 {
        format!("分解失败：共 {failed} 件未能分解{bal_suffix}")
    } else if opened_capsules == 0 && succeeded == 0 && failed == 0 {
        if other_skipped > 0 {
            format!("已同步战利品：跳过 {other_skipped} 件不可分解或已失效项{bal_suffix}")
        } else if skipped_statstones > 0 {
            format!("没有其他可分解为{essence_name}的战利品（已跳过 {skipped_statstones} 件永恒星碑碎片）")
        } else {
            empty_msg.to_string()
        }
    } else {
        format!("完成：{}{bal_suffix}", parts.join("，"))
    }
}

fn loot_display_name(item: &LootItem) -> String {
    if !item.item_desc.trim().is_empty() {
        item.item_desc.trim().to_string()
    } else if !item.localized_name.trim().is_empty() {
        item.localized_name.trim().to_string()
    } else {
        item.loot_id.trim().to_string()
    }
}

enum CraftAttemptOutcome {
    Ok,
    Cancelled,
    Err(LcuWriteError, Duration, usize),
}

async fn craft_loot_with_retry(
    client: &LcuClient,
    app: &AppHandle,
    step_prog: &LolToolProgress,
    recipe_name: &str,
    loot_id: &str,
    repeat: u32,
    item_label: &str,
) -> CraftAttemptOutcome {
    let mut attempt = 0usize;
    let max_retries = RETRY_BACKOFF_SECS.len();
    loop {
        let attempt_num = attempt + 1;
        let Some((res, rtt)) =
            run_cancelable(client.craft_loot_once(recipe_name, loot_id, repeat)).await
        else {
            return CraftAttemptOutcome::Cancelled;
        };
        match res {
            Ok(()) => return CraftAttemptOutcome::Ok,
            Err(err) if err.kind == LcuErrorKind::Retryable && attempt < max_retries => {
                let backoff_secs = RETRY_BACKOFF_SECS[attempt];
                crate::log(
                    "lol",
                    &format!("战利品操作重试：{item_label}"),
                    &err.log_detail(rtt.as_millis(), attempt_num),
                    false,
                );
                if wait_retry_countdown(
                    app,
                    step_prog,
                    backoff_secs,
                    item_label,
                    &err.message,
                    attempt + 1,
                    max_retries,
                )
                .await
                {
                    return CraftAttemptOutcome::Cancelled;
                }
                attempt += 1;
            }
            Err(err) => return CraftAttemptOutcome::Err(err, rtt, attempt_num),
        }
    }
}

async fn disenchant_items(
    client: &LcuClient,
    app: &AppHandle,
    run_id: u64,
    task: &str,
    target_currency: &str,
    fail_prefix: &str,
    initial_essence: Option<u64>,
    targets: Vec<LootItem>,
) -> DisenchantStats {
    let total: usize = targets.iter().map(|i| i.count as usize).sum();
    let mut stats = DisenchantStats {
        done: 0,
        total,
        succeeded: 0,
        skipped: 0,
        failed: 0,
        gained: 0,
        cancelled: false,
        abort_reason: None,
        failure_reasons: Vec::new(),
    };

    for item in targets {
        if TASK_CANCEL.load(Ordering::SeqCst) {
            stats.cancelled = true;
            break;
        }
        let label = loot_display_name(&item);
        let Some(plan) = resolve_disenchant_plan_live(client, &item, target_currency, false).await
        else {
            stats.cancelled = true;
            break;
        };
        let (mut current_recipe, mut fallback_queue) = match plan {
            DisenchantResolution::Ready { primary, fallbacks } => (primary, fallbacks),
            DisenchantResolution::NotDisenchantable(reason) => {
                set_cached_disenchant_cap(&item, false);
                let cnt = item.count as usize;
                stats.done += cnt;
                stats.skipped += cnt;
                crate::log(
                    "lol",
                    &format!("跳过不可分解战利品：{label}"),
                    &format!("{} | {reason}", item_diag_context(&item, "")),
                    false,
                );
                continue;
            }
        };

        let mut tried_recipes: HashSet<String> = HashSet::new();
        tried_recipes.insert(current_recipe.to_ascii_lowercase());
        let mut did_refresh_for_item = false;
        let mut chunk_cap = DISENCHANT_CHUNK;
        let mut active_item = item;
        let mut remaining = active_item.count;

        while remaining > 0 {
            if TASK_CANCEL.load(Ordering::SeqCst) {
                stats.cancelled = true;
                break;
            }
            let chunk = remaining.min(chunk_cap);
            let msg = if chunk > 1 {
                format!("正在分解 {label} ×{chunk}（{}/{total}）…", stats.done)
            } else {
                format!("正在分解 {label}（{}/{total}）…", stats.done)
            };
            let mut step_prog = LolToolProgress::new(task, run_id, "disenchanting", msg);
            step_prog.done = stats.done;
            step_prog.total = total;
            step_prog.succeeded = stats.succeeded;
            step_prog.skipped = stats.skipped;
            step_prog.failed = stats.failed;
            step_prog.essence_delta = stats.gained as i64;
            step_prog.remaining_essence = initial_essence.map(|b| b.saturating_add(stats.gained));
            step_prog.current_item = Some(label.clone());
            step_prog.failure_reasons = stats.failure_reasons.clone();
            publish_progress(app, step_prog.clone());

            match craft_loot_with_retry(
                client,
                app,
                &step_prog,
                &current_recipe,
                &active_item.loot_id,
                chunk,
                &label,
            )
            .await
            {
                CraftAttemptOutcome::Ok => {
                    let c = chunk as usize;
                    stats.done += c;
                    stats.succeeded += c;
                    stats.gained += active_item.disenchant_value.saturating_mul(chunk as u64);
                    remaining -= chunk;
                }
                CraftAttemptOutcome::Cancelled => {
                    stats.cancelled = true;
                    break;
                }
                CraftAttemptOutcome::Err(err, rtt, attempts) => {
                    if err.kind == LcuErrorKind::Disconnected {
                        clear_lcu_creds_cache();
                        stats.done += 1;
                        stats.failed += 1;
                        push_failure_reason(
                            &mut stats.failure_reasons,
                            format!("{label}：{}", err.message),
                        );
                        crate::log(
                            "lol",
                            &format!("{fail_prefix}：{label}"),
                            &format!(
                                "{} | {}",
                                item_diag_context(&active_item, &current_recipe),
                                err.log_detail(rtt.as_millis(), attempts)
                            ),
                            false,
                        );
                        stats.abort_reason = Some(err.message);
                        break;
                    }
                    if chunk > 1 {
                        // 高堆叠批次失败自动降级为 repeat = 1 逐件分解
                        chunk_cap = 1;
                        crate::log(
                            "lol",
                            &format!("批量分解降级逐件：{label}（×{chunk}）"),
                            &format!(
                                "{} | {}",
                                item_diag_context(&active_item, &current_recipe),
                                err.log_detail(rtt.as_millis(), attempts)
                            ),
                            false,
                        );
                        continue;
                    }
                    if err.kind == LcuErrorKind::Rejected {
                        // 1. 优先切换未尝试过的权威/备用配方
                        if let Some(pos) = fallback_queue
                            .iter()
                            .position(|r| !tried_recipes.contains(&r.to_ascii_lowercase()))
                        {
                            current_recipe = fallback_queue.remove(pos);
                            tried_recipes.insert(current_recipe.to_ascii_lowercase());
                            continue;
                        }
                        // 2. 每件战利品最多强刷一次 LCU 战利品缓存以自愈幽灵项或旧配方
                        if !did_refresh_for_item {
                            did_refresh_for_item = true;
                            let _ = run_cancelable(client.refresh_player_loot_force()).await;
                            if sleep_cancelable(Duration::from_millis(250)).await {
                                stats.cancelled = true;
                                break;
                            }
                            if let Some(Ok(fresh_loot)) = run_cancelable(client.player_loot()).await
                            {
                                let fresh_opt = fresh_loot
                                    .into_iter()
                                    .find(|i| i.loot_id.eq_ignore_ascii_case(&active_item.loot_id));
                                match fresh_opt {
                                    None => {
                                        let rest = remaining as usize;
                                        stats.done += rest;
                                        stats.skipped += rest;
                                        crate::log(
                                            "lol",
                                            &format!("已同步战利品：{label}"),
                                            &format!(
                                                "{} | 强制刷新后该项已不在背包中",
                                                item_diag_context(&active_item, &current_recipe)
                                            ),
                                            true,
                                        );
                                        break;
                                    }
                                    Some(fresh_item) if fresh_item.count == 0 => {
                                        let rest = remaining as usize;
                                        stats.done += rest;
                                        stats.skipped += rest;
                                        crate::log(
                                            "lol",
                                            &format!("已同步战利品：{label}"),
                                            &format!(
                                                "{} | 强制刷新后该项数量已为 0",
                                                item_diag_context(&fresh_item, &current_recipe)
                                            ),
                                            true,
                                        );
                                        break;
                                    }
                                    Some(fresh_item) => {
                                        active_item = fresh_item;
                                        let Some(fresh_plan) = resolve_disenchant_plan_live(
                                            client,
                                            &active_item,
                                            target_currency,
                                            true,
                                        )
                                        .await
                                        else {
                                            stats.cancelled = true;
                                            break;
                                        };
                                        match fresh_plan {
                                            DisenchantResolution::NotDisenchantable(reason) => {
                                                set_cached_disenchant_cap(&active_item, false);
                                                let rest = remaining as usize;
                                                stats.done += rest;
                                                stats.skipped += rest;
                                                crate::log(
                                                    "lol",
                                                    &format!("跳过不可分解战利品：{label}"),
                                                    &format!(
                                                        "{} | 刷新后确认不可分解：{reason}",
                                                        item_diag_context(
                                                            &active_item,
                                                            &current_recipe
                                                        )
                                                    ),
                                                    false,
                                                );
                                                break;
                                            }
                                            DisenchantResolution::Ready { primary, fallbacks } => {
                                                let mut next_candidates = Vec::new();
                                                if !tried_recipes
                                                    .contains(&primary.to_ascii_lowercase())
                                                {
                                                    next_candidates.push(primary);
                                                }
                                                for fb in fallbacks {
                                                    if !tried_recipes
                                                        .contains(&fb.to_ascii_lowercase())
                                                        && !next_candidates
                                                            .iter()
                                                            .any(|x| x.eq_ignore_ascii_case(&fb))
                                                    {
                                                        next_candidates.push(fb);
                                                    }
                                                }
                                                if !next_candidates.is_empty() {
                                                    current_recipe = next_candidates.remove(0);
                                                    tried_recipes.insert(
                                                        current_recipe.to_ascii_lowercase(),
                                                    );
                                                    fallback_queue = next_candidates;
                                                    continue;
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        // 3. 确定性业务拒单且自愈无效：缓存禁用态并记录完整诊断字段
                        set_cached_disenchant_cap(&active_item, false);
                        let rest = remaining as usize;
                        stats.done += rest;
                        stats.failed += rest;
                        push_failure_reason(
                            &mut stats.failure_reasons,
                            format!("{label}：{}", err.message),
                        );
                        crate::log(
                            "lol",
                            &format!("{fail_prefix}：{label}"),
                            &format!(
                                "{} | {}",
                                item_diag_context(&active_item, &current_recipe),
                                err.log_detail(rtt.as_millis(), attempts)
                            ),
                            false,
                        );
                        break;
                    }
                    // 非 Rejected 瞬时错误（重试耗尽）
                    stats.done += 1;
                    stats.failed += 1;
                    remaining -= 1;
                    push_failure_reason(
                        &mut stats.failure_reasons,
                        format!("{label}：{}", err.message),
                    );
                    crate::log(
                        "lol",
                        &format!("{fail_prefix}：{label}"),
                        &format!(
                            "{} | {}",
                            item_diag_context(&active_item, &current_recipe),
                            err.log_detail(rtt.as_millis(), attempts)
                        ),
                        false,
                    );
                }
            }

            if stats.cancelled || stats.abort_reason.is_some() {
                break;
            }
            if stats.done < total && sleep_cancelable(DISENCHANT_DELAY).await {
                stats.cancelled = true;
                break;
            }
        }

        if stats.cancelled || stats.abort_reason.is_some() {
            break;
        }
    }

    stats
}

fn loot_signature(loot: &[LootItem]) -> Vec<(String, u32)> {
    let mut sig: Vec<(String, u32)> = loot
        .iter()
        .filter(|i| has_valid_loot_id(i) && i.count > 0)
        .map(|i| (i.loot_id.clone(), i.count))
        .collect();
    sig.sort();
    sig
}

#[tauri::command]
pub async fn lol_tools_disenchant_be(app: AppHandle) -> Result<LolToolProgress, String> {
    let guard = begin_task(&app, "disenchant_be")?;
    let run_id = guard.run_id;

    let client = match run_cancelable(LcuClient::connect_async()).await {
        Some(Ok(c)) => c,
        Some(Err(e)) => {
            guard.set_error(&e);
            return Err(e);
        }
        None => {
            let mut res = LolToolProgress::new("disenchant_be", run_id, "done", "已手动停止任务");
            res.running = false;
            res.finished = true;
            res.cancelled = true;
            guard.emit_final(&res);
            return Ok(res);
        }
    };

    let (before_be_res, loot_res) = match run_cancelable(async {
        tokio::join!(client.wallet_be(), client.player_loot())
    })
    .await
    {
        Some(pair) => pair,
        None => {
            let mut res = LolToolProgress::new("disenchant_be", run_id, "done", "已手动停止任务");
            res.running = false;
            res.finished = true;
            res.cancelled = true;
            guard.emit_final(&res);
            return Ok(res);
        }
    };

    let before_be = before_be_res.ok();
    let mut loot = match loot_res {
        Ok(l) => l,
        Err(e) => {
            guard.set_error(&e);
            return Err(e);
        }
    };

    let mut opened_capsules = 0usize;
    let mut cap_failed = 0usize;
    let mut cap_done_total = 0usize;
    let mut cap_total_all = 0usize;
    let mut unopenable_caps: HashSet<String> = HashSet::new();
    let mut cancelled = false;
    let mut abort_reason: Option<String> = None;
    let mut cap_failure_reasons: Vec<String> = Vec::new();

    // 最多 3 轮开启英雄胶囊，兼容荣耀英雄魔法引擎开出次级胶囊的情况
    for _round in 0..3 {
        if TASK_CANCEL.load(Ordering::SeqCst) {
            cancelled = true;
            break;
        }
        let capsules: Vec<LootItem> = loot
            .iter()
            .filter(|i| is_champion_capsule(i) && !unopenable_caps.contains(&i.loot_id))
            .cloned()
            .collect();
        if capsules.is_empty() {
            break;
        }
        let cap_total: usize = capsules.iter().map(|c| c.count as usize).sum();
        cap_total_all += cap_total;
        let mut cap_done = 0usize;
        let mut opened_this_round = 0usize;

        for cap in &capsules {
            if TASK_CANCEL.load(Ordering::SeqCst) {
                cancelled = true;
                break;
            }
            let cap_label = {
                let name = loot_display_name(cap);
                if name.eq_ignore_ascii_case(&cap.loot_id) {
                    format!("英雄胶囊（{}）", cap.loot_id)
                } else {
                    name
                }
            };
            let recipes = match run_cancelable(client.loot_recipes(&cap.loot_id)).await {
                Some(Ok(r)) => r,
                Some(Err(e)) => {
                    cap_done += cap.count as usize;
                    cap_done_total += cap.count as usize;
                    cap_failed += cap.count as usize;
                    push_failure_reason(
                        &mut cap_failure_reasons,
                        format!("{cap_label}：查询配方失败"),
                    );
                    crate::log(
                        "lol",
                        &format!("查询胶囊配方失败：{}", cap.loot_id),
                        &e,
                        false,
                    );
                    continue;
                }
                None => {
                    cancelled = true;
                    break;
                }
            };
            let Some(recipe_name) = select_keyless_open_recipe(&recipes, &cap.loot_id) else {
                unopenable_caps.insert(cap.loot_id.clone());
                cap_done += cap.count as usize;
                cap_done_total += cap.count as usize;
                crate::log(
                    "lol",
                    &format!("跳过英雄胶囊（无可用无钥匙开启配方）：{cap_label}"),
                    &cap.loot_id,
                    false,
                );
                continue;
            };
            for _ in 0..cap.count {
                if TASK_CANCEL.load(Ordering::SeqCst) {
                    cancelled = true;
                    break;
                }
                cap_done += 1;
                cap_done_total += 1;
                let mut cap_prog = LolToolProgress::new(
                    "disenchant_be",
                    run_id,
                    "opening_capsules",
                    format!("正在开启 {cap_label}（{cap_done}/{cap_total}）…"),
                );
                cap_prog.done = cap_done;
                cap_prog.total = cap_total;
                cap_prog.succeeded = opened_capsules;
                cap_prog.failed = cap_failed;
                cap_prog.current_item = Some(cap_label.clone());
                cap_prog.remaining_essence = before_be;
                cap_prog.failure_reasons = cap_failure_reasons.clone();
                publish_progress(&app, cap_prog.clone());

                match craft_loot_with_retry(
                    &client,
                    &app,
                    &cap_prog,
                    &recipe_name,
                    &cap.loot_id,
                    1,
                    &cap_label,
                )
                .await
                {
                    CraftAttemptOutcome::Ok => {
                        opened_capsules += 1;
                        opened_this_round += 1;
                    }
                    CraftAttemptOutcome::Cancelled => {
                        cap_done = cap_done.saturating_sub(1);
                        cap_done_total = cap_done_total.saturating_sub(1);
                        cancelled = true;
                        break;
                    }
                    CraftAttemptOutcome::Err(err, rtt, attempts) => {
                        cap_failed += 1;
                        push_failure_reason(
                            &mut cap_failure_reasons,
                            format!("{cap_label}：{}", err.message),
                        );
                        crate::log(
                            "lol",
                            &format!("开启英雄胶囊失败：{}", cap.loot_id),
                            &err.log_detail(rtt.as_millis(), attempts),
                            false,
                        );
                        if err.kind == LcuErrorKind::Disconnected {
                            clear_lcu_creds_cache();
                            abort_reason = Some(err.message);
                            break;
                        }
                    }
                }
                if cap_done < cap_total && sleep_cancelable(CAPSULE_OPEN_DELAY).await {
                    cancelled = true;
                    break;
                }
            }
            if cancelled || abort_reason.is_some() {
                break;
            }
        }
        if opened_this_round == 0 || cancelled || abort_reason.is_some() {
            break;
        }

        // 仅在观测到背包签名相对开胶囊前确实发生变化后，连续两次一致才判稳定，防止 LCU 延迟提前退出
        let before_sig = loot_signature(&loot);
        let mut prev_sig = before_sig.clone();
        let mut saw_change = false;
        for poll in 0..CAPSULE_SETTLE_POLLS {
            if sleep_cancelable(CAPSULE_SETTLE_DELAY).await {
                cancelled = true;
                break;
            }
            match run_cancelable(client.player_loot()).await {
                Some(Ok(refreshed)) => {
                    let new_sig = loot_signature(&refreshed);
                    loot = refreshed;
                    if new_sig != before_sig {
                        saw_change = true;
                    }
                    if saw_change && poll > 0 && new_sig == prev_sig {
                        break;
                    }
                    prev_sig = new_sig;
                }
                Some(Err(_)) => break,
                None => {
                    cancelled = true;
                    break;
                }
            }
        }
        if !cancelled && !saw_change {
            if sleep_cancelable(CAPSULE_SETTLE_DELAY).await {
                cancelled = true;
            } else if let Some(Ok(refreshed)) = run_cancelable(client.player_loot()).await {
                loot = refreshed;
            }
        }
        if cancelled {
            break;
        }
    }

    let targets: Vec<LootItem> = loot
        .into_iter()
        .filter(|i| is_be_disenchantable(i))
        .collect();
    let stats = if cancelled || abort_reason.is_some() {
        DisenchantStats {
            done: 0,
            total: targets.iter().map(|i| i.count as usize).sum(),
            succeeded: 0,
            skipped: 0,
            failed: 0,
            gained: 0,
            cancelled,
            abort_reason: abort_reason.clone(),
            failure_reasons: Vec::new(),
        }
    } else {
        disenchant_items(
            &client,
            &app,
            run_id,
            "disenchant_be",
            "CURRENCY_champion",
            "分解蓝精萃战利品失败",
            before_be,
            targets,
        )
        .await
    };

    let cap_aborted = cancelled || abort_reason.is_some();
    let total_failed = cap_failed + stats.failed;
    let final_cancelled = cancelled || stats.cancelled;
    let final_abort = abort_reason.or(stats.abort_reason);
    let mut all_reasons = cap_failure_reasons;
    for r in stats.failure_reasons {
        push_failure_reason(&mut all_reasons, r);
    }

    let after_be = if final_cancelled || final_abort.is_some() {
        None
    } else if opened_capsules == 0 && stats.succeeded == 0 && total_failed == 0 {
        before_be
    } else {
        settle_wallet_after_write(
            &client,
            true,
            before_be,
            opened_capsules > 0 || stats.succeeded > 0,
        )
        .await
    };

    // 优先使用真实钱包差值作为 essence_delta，准确计入胶囊直接产出的蓝精萃
    let (essence_delta, delta_label) = match (before_be, after_be) {
        (Some(before), Some(after)) => {
            let diff = after as i64 - before as i64;
            (diff, format!("实际 +{}", diff.max(0)))
        }
        _ => (stats.gained as i64, format!("预计 +{}", stats.gained)),
    };

    let bal_suffix = after_be
        .map(|v| format!("，当前蓝精萃 {v}"))
        .unwrap_or_default();
    let summary = build_disenchant_summary(
        "蓝精萃",
        "没有可开启的英雄胶囊或可分解为蓝色精萃的战利品",
        opened_capsules,
        stats.succeeded,
        stats.skipped,
        0,
        total_failed,
        &delta_label,
        &bal_suffix,
        final_cancelled,
        final_abort.as_deref(),
    );
    crate::log(
        "lol",
        "一键转蓝色精萃",
        &summary,
        total_failed == 0 && final_abort.is_none(),
    );

    let (final_done, final_total, final_succeeded) = if cap_aborted {
        (cap_done_total, cap_total_all.max(cap_done_total), opened_capsules)
    } else if stats.total == 0 && cap_total_all > 0 {
        (cap_done_total, cap_total_all, opened_capsules)
    } else {
        (
            cap_done_total + stats.done,
            cap_total_all + stats.total,
            opened_capsules + stats.succeeded,
        )
    };

    let mut result = LolToolProgress::new("disenchant_be", run_id, "done", summary);
    result.running = false;
    result.done = final_done;
    result.total = final_total;
    result.succeeded = final_succeeded;
    result.skipped = stats.skipped;
    result.failed = total_failed;
    result.essence_delta = essence_delta;
    result.finished = true;
    result.cancelled = final_cancelled;
    result.remaining_essence = after_be.or_else(|| before_be.map(|b| b.saturating_add(stats.gained)));
    result.failure_reasons = all_reasons;
    guard.emit_final(&result);
    Ok(result)
}

#[tauri::command]
pub async fn lol_tools_disenchant_oe(
    app: AppHandle,
    skip_statstones: Option<bool>,
) -> Result<LolToolProgress, String> {
    let guard = begin_task(&app, "disenchant_oe")?;
    let run_id = guard.run_id;
    let skip_stat = skip_statstones.unwrap_or(false);

    let client = match run_cancelable(LcuClient::connect_async()).await {
        Some(Ok(c)) => c,
        Some(Err(e)) => {
            guard.set_error(&e);
            return Err(e);
        }
        None => {
            let mut res = LolToolProgress::new("disenchant_oe", run_id, "done", "已手动停止任务");
            res.running = false;
            res.finished = true;
            res.cancelled = true;
            guard.emit_final(&res);
            return Ok(res);
        }
    };

    let (before_oe_res, loot_res) = match run_cancelable(async {
        tokio::join!(client.wallet_oe(), client.player_loot())
    })
    .await
    {
        Some(pair) => pair,
        None => {
            let mut res = LolToolProgress::new("disenchant_oe", run_id, "done", "已手动停止任务");
            res.running = false;
            res.finished = true;
            res.cancelled = true;
            guard.emit_final(&res);
            return Ok(res);
        }
    };

    let before_oe = before_oe_res.ok();
    let loot = match loot_res {
        Ok(l) => l,
        Err(e) => {
            guard.set_error(&e);
            return Err(e);
        }
    };

    let skipped_statstones: usize = if skip_stat {
        loot.iter()
            .filter(|i| is_oe_disenchantable(i) && is_statstone_shard(i))
            .map(|i| i.count as usize)
            .sum()
    } else {
        0
    };

    let targets: Vec<LootItem> = loot
        .into_iter()
        .filter(|i| is_oe_disenchantable_with_opts(i, skip_stat))
        .collect();
    let stats = disenchant_items(
        &client,
        &app,
        run_id,
        "disenchant_oe",
        "CURRENCY_cosmetic",
        "分解橙精萃战利品失败",
        before_oe,
        targets,
    )
    .await;

    let after_oe = if stats.cancelled || stats.abort_reason.is_some() {
        None
    } else if stats.succeeded == 0 && stats.failed == 0 {
        before_oe
    } else {
        settle_wallet_after_write(&client, false, before_oe, stats.succeeded > 0).await
    };

    let (essence_delta, delta_label) = match (before_oe, after_oe) {
        (Some(before), Some(after)) => {
            let diff = after as i64 - before as i64;
            (diff, format!("实际 +{}", diff.max(0)))
        }
        _ => (stats.gained as i64, format!("预计 +{}", stats.gained)),
    };

    let bal_suffix = after_oe
        .map(|v| format!("，当前橙精萃 {v}"))
        .unwrap_or_default();
    let total_skipped = skipped_statstones + stats.skipped;
    let summary = build_disenchant_summary(
        "橙精萃",
        "没有可分解为橙色精萃的战利品",
        0,
        stats.succeeded,
        total_skipped,
        skipped_statstones,
        stats.failed,
        &delta_label,
        &bal_suffix,
        stats.cancelled,
        stats.abort_reason.as_deref(),
    );
    crate::log(
        "lol",
        "一键转橙色精萃",
        &summary,
        stats.failed == 0 && stats.abort_reason.is_none(),
    );

    let mut result = LolToolProgress::new("disenchant_oe", run_id, "done", summary);
    result.running = false;
    result.done = stats.done;
    result.total = stats.total;
    result.succeeded = stats.succeeded;
    result.failed = stats.failed;
    result.skipped = total_skipped;
    result.essence_delta = essence_delta;
    result.finished = true;
    result.cancelled = stats.cancelled;
    result.remaining_essence = after_oe.or_else(|| before_oe.map(|b| b.saturating_add(stats.gained)));
    result.failure_reasons = stats.failure_reasons;
    guard.emit_final(&result);
    Ok(result)
}

fn respond_icon_bytes(
    responder: tauri::UriSchemeResponder,
    status: u16,
    content_type: &str,
    cache_control: &str,
    body: Vec<u8>,
) {
    let resp = tauri::http::Response::builder()
        .status(status)
        .header("Content-Type", content_type)
        .header("Cache-Control", cache_control)
        .header("Access-Control-Allow-Origin", "*")
        .body(body)
        .unwrap_or_else(|_| {
            tauri::http::Response::builder()
                .status(500)
                .body(Vec::new())
                .expect("empty 500 response")
        });
    responder.respond(resp);
}

async fn read_cached_icon_file(path: &Path) -> Option<Vec<u8>> {
    let read_path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let bytes = fs::read(read_path).ok()?;
        is_valid_png(&bytes).then_some(bytes)
    })
    .await
    .ok()
    .flatten()
}

async fn fetch_or_cache_champion_icon(id: i32) -> Option<Vec<u8>> {
    let cache_path = champion_icon_cache_path(id);
    if let Some(cached) = read_cached_icon_file(&cache_path).await {
        return Some(cached);
    }

    let id_lock = icon_inflight_lock(id);
    let _guard = id_lock.lock().await;
    if let Some(cached) = read_cached_icon_file(&cache_path).await {
        return Some(cached);
    }

    let had_cached = get_cached_lcu_creds().is_some();
    let client = LcuClient::connect_cached_async().await.ok()?;
    let bytes = match client.champion_icon_bytes_once(id).await {
        Ok(opt) => opt,
        Err(true) if had_cached => {
            // 换号或重启客户端后旧凭据失效，清缓存后允许单次重连重试
            let fresh = LcuClient::connect_async().await.ok()?;
            fresh.champion_icon_bytes_once(id).await.ok().flatten()
        }
        Err(_) => None,
    }?;
    let to_write = bytes.clone();
    let _ = tokio::task::spawn_blocking(move || {
        let _ = crate::atomic_write(&cache_path, &to_write, false);
    })
    .await;
    Some(bytes)
}

pub fn handle_icon_protocol<R: tauri::Runtime>(
    _ctx: tauri::UriSchemeContext<'_, R>,
    request: tauri::http::Request<Vec<u8>>,
    responder: tauri::UriSchemeResponder,
) {
    let Some(id) = parse_icon_champion_id(request.uri().path()) else {
        respond_icon_bytes(responder, 400, "text/plain; charset=utf-8", "no-store", Vec::new());
        return;
    };
    tauri::async_runtime::spawn(async move {
        match fetch_or_cache_champion_icon(id).await {
            Some(bytes) => {
                respond_icon_bytes(
                    responder,
                    200,
                    "image/png",
                    "public, max-age=86400",
                    bytes,
                );
            }
            None => {
                respond_icon_bytes(responder, 404, "text/plain; charset=utf-8", "no-store", Vec::new());
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_loot(loot_id: &str, loot_type: &str, count: u32) -> LootItem {
        LootItem {
            loot_id: loot_id.into(),
            loot_type: loot_type.into(),
            count,
            ..Default::default()
        }
    }

    #[test]
    fn parses_lcu_cmdline_quoted_values_and_lockfile_pid() {
        let args = vec![
            "LeagueClientUx.exe".into(),
            "--app-port=\"54321\"".into(),
            "\"--remoting-auth-token=abcXYZ_123\"".into(),
        ];
        assert_eq!(
            parse_lcu_args(&args),
            Some(LcuCredentials {
                port: 54321,
                token: "abcXYZ_123".into(),
            })
        );

        let args_value_quoted = vec![
            "--app-port=61234".into(),
            "--remoting-auth-token=\"quotedToken99\"".into(),
        ];
        assert_eq!(
            parse_lcu_args(&args_value_quoted),
            Some(LcuCredentials {
                port: 61234,
                token: "quotedToken99".into(),
            })
        );

        let entry = parse_lockfile_entry("LeagueClient:9999:54321:tok987:https").unwrap();
        assert_eq!(entry.pid, Some(9999));
        assert_eq!(
            entry.creds,
            LcuCredentials {
                port: 54321,
                token: "tok987".into(),
            }
        );
        assert_eq!(
            parse_lockfile("LeagueClient:9999:54321:tok987:https"),
            Some(entry.creds)
        );

        let mut alive = HashSet::new();
        alive.insert(9999);
        assert!(is_lockfile_pid_alive(Some(9999), &alive));
        assert!(!is_lockfile_pid_alive(Some(8888), &alive));
        assert!(!is_lockfile_pid_alive(None, &alive));
        assert_eq!(base64_encode(b"riot:test"), "cmlvdDp0ZXN0");
    }

    #[test]
    fn collects_lockfile_candidates_from_exe_lol_root_parent_and_drives() {
        let exe_dirs = vec![PathBuf::from(r"D:\Games\LOL\LeagueClient")];
        let root = PathBuf::from(r"E:\CustomLOL\TCLS");
        let cands = collect_lockfile_candidates(&exe_dirs, Some(&root));
        assert!(cands.contains(&PathBuf::from(r"D:\Games\LOL\LeagueClient\lockfile")));
        assert!(cands.contains(&PathBuf::from(r"E:\CustomLOL\TCLS\LeagueClient\lockfile")));
        assert!(cands.contains(&PathBuf::from(r"E:\CustomLOL\LeagueClient\lockfile")));
        assert!(cands.contains(&PathBuf::from(
            r"D:\WeGameApps\英雄联盟\LeagueClient\lockfile"
        )));
    }

    #[test]
    fn evaluates_purchase_response_body_and_wallet_verification() {
        // validationErrors: INSUFFICIENT_FUNDS
        let res = evaluate_purchase_response(
            200,
            r#"{"validationErrors":[{"errorCode":"INSUFFICIENT_FUNDS","message":"not enough"}]}"#,
        );
        match res {
            PurchaseEvalOutcome::Error(e) => {
                assert_eq!(e.kind, LcuErrorKind::Rejected);
                assert_eq!(e.message, "蓝精萃不足");
            }
            other => panic!("unexpected: {other:?}"),
        }

        // validationErrors: ALREADY_OWNED -> 不计失败
        let owned = evaluate_purchase_response(
            200,
            r#"{"validationErrors":[{"errorCode":"ALREADY_OWNED","message":"already owned"}]}"#,
        );
        assert_eq!(owned, PurchaseEvalOutcome::AlreadyOwned);

        // top-level errorCode: RATE_LIMITED -> 可重试 + 可读中文
        let rate_limited = evaluate_purchase_response(
            200,
            r#"{"errorCode":"RATE_LIMITED","message":"too fast"}"#,
        );
        match rate_limited {
            PurchaseEvalOutcome::Error(e) => {
                assert_eq!(e.kind, LcuErrorKind::Retryable);
                assert_eq!(e.message, "商店请求过于频繁");
            }
            other => panic!("unexpected: {other:?}"),
        }

        // top-level errorCode: REQUEST_IN_PROGRESS -> 可重试 + 可读中文
        let in_prog = evaluate_purchase_response(
            409,
            r#"{"errorCode":"REQUEST_IN_PROGRESS","message":"busy"}"#,
        );
        match in_prog {
            PurchaseEvalOutcome::Error(e) => {
                assert_eq!(e.kind, LcuErrorKind::Retryable);
                assert_eq!(e.message, "上一笔订单仍在处理中");
            }
            other => panic!("unexpected: {other:?}"),
        }

        // 显式空 transactions 数组 -> EmptyTransactions，再结合钱包核验
        let empty_tx = evaluate_purchase_response(
            200,
            r#"{"items":[],"transactions":[],"useRMSConfirmation":true}"#,
        );
        assert_eq!(
            empty_tx,
            PurchaseEvalOutcome::EmptyTransactions { use_rms: true }
        );
        assert!(!verify_empty_transactions_deducted(1000, Some(1000), 450));
        assert!(!verify_empty_transactions_deducted(1000, None, 450));
        assert!(verify_empty_transactions_deducted(1000, Some(550), 450));

        // 正常成交
        let ok = evaluate_purchase_response(
            200,
            r#"{"transactions":[{"transactionId":"tx-1"}],"useRMSConfirmation":false}"#,
        );
        assert_eq!(ok, PurchaseEvalOutcome::Confirmed { use_rms: false });
    }

    #[test]
    fn classifies_retryable_vs_disconnected_and_adaptive_delay() {
        // 429 / 5xx / TOO_MANY_REQUESTS / 超时 -> 可重试
        assert_eq!(
            classify_http_error(429, None, None).kind,
            LcuErrorKind::Retryable
        );
        assert_eq!(
            classify_http_error(503, None, None).kind,
            LcuErrorKind::Retryable
        );
        assert_eq!(
            classify_http_error(400, Some("TOO_MANY_REQUESTS"), None).kind,
            LcuErrorKind::Retryable
        );
        assert_eq!(
            classify_transport_error(true, false, "operation timed out").kind,
            LcuErrorKind::Retryable
        );

        // 401 / 403 / 连接被拒 -> 立即终止
        assert_eq!(
            classify_http_error(401, None, None).kind,
            LcuErrorKind::Disconnected
        );
        assert_eq!(
            classify_http_error(403, None, None).kind,
            LcuErrorKind::Disconnected
        );
        assert_eq!(
            classify_transport_error(false, true, "tcp connect error: os error 10061").kind,
            LcuErrorKind::Disconnected
        );

        // AIMD 自适应购买节流器：高速起跑 -> RTT 缩放 -> RMS 下限 -> 重试/慢响应降速 -> 连续 3 笔干净平滑回落 -> 失败降速与上限截断
        let mut pacer = BuyPacer::new();
        assert_eq!(
            pacer.next_delay(Duration::from_millis(120), false, false),
            BUY_MIN_DELAY
        );
        assert_eq!(
            pacer.next_delay(Duration::from_millis(800), false, false),
            Duration::from_millis(360)
        );
        assert_eq!(
            pacer.next_delay(Duration::from_millis(120), false, true),
            BUY_RMS_MIN_DELAY
        );
        // 触发重试 -> 立即升压到 >= 700ms
        let retry_delay = pacer.next_delay(Duration::from_millis(150), true, false);
        assert!(retry_delay >= Duration::from_millis(700));
        // 连续 3 笔干净快速响应 -> 平滑下降 150ms
        assert_eq!(
            pacer.next_delay(Duration::from_millis(100), false, false),
            retry_delay
        );
        assert_eq!(
            pacer.next_delay(Duration::from_millis(100), false, false),
            retry_delay
        );
        assert_eq!(
            pacer.next_delay(Duration::from_millis(100), false, false),
            retry_delay - Duration::from_millis(150)
        );
        // 慢响应（>= 1200ms）温和升压
        let slow_delay = pacer.next_delay(Duration::from_millis(1200), false, false);
        assert!(slow_delay >= Duration::from_millis(800));
        // 连续失败升压且绝不超过 BUY_MAX_DELAY
        let mut capped = Duration::ZERO;
        for _ in 0..8 {
            capped = pacer.on_failure();
        }
        assert_eq!(capped, BUY_MAX_DELAY);
    }

    #[test]
    fn plans_budget_with_and_without_stop_on_unaffordable_priority() {
        let champs = vec![
            ChampionEntry {
                id: 1,
                name: "安妮".into(),
                tags: vec![],
                be_price: 450,
                original_price: 450,
                owned: false,
            },
            ChampionEntry {
                id: 2,
                name: "奥拉夫".into(),
                tags: vec![],
                be_price: 1350,
                original_price: 1350,
                owned: true,
            },
            ChampionEntry {
                id: 3,
                name: "亚索".into(),
                tags: vec![],
                be_price: 3150,
                original_price: 3150,
                owned: false,
            },
            ChampionEntry {
                id: 4,
                name: "盖伦".into(),
                tags: vec![],
                be_price: 450,
                original_price: 450,
                owned: false,
            },
            ChampionEntry {
                id: 5,
                name: "盲僧".into(),
                tags: vec![],
                be_price: 1350,
                original_price: 1350,
                owned: false,
            },
        ];

        // 优先 [3(3150), 2(已拥有), 5(1350)]，预算 2000，开启补齐：
        // stop_on_unaffordable_priority = false -> 跳过 3，买 5(1350) + 补齐 1(450) = 1800，余 200
        let skip_mode = plan_affordable_champions(&champs, &[3, 2, 5], true, false, 2000);
        let ids_skip: Vec<i32> = skip_mode.to_buy.iter().map(|c| c.id).collect();
        assert_eq!(ids_skip, vec![5, 1]);
        assert_eq!(skip_mode.estimated_cost, 1800);
        assert_eq!(skip_mode.estimated_remaining, 200);
        assert!(skip_mode.stopped_by_priority.is_none());

        // stop_on_unaffordable_priority = true -> 遇到 3(3150 > 2000) 立即停止后续优先和补齐
        let stop_mode = plan_affordable_champions(&champs, &[3, 2, 5], true, true, 2000);
        assert!(stop_mode.to_buy.is_empty());
        assert_eq!(stop_mode.estimated_cost, 0);
        assert_eq!(stop_mode.estimated_remaining, 2000);
        assert_eq!(stop_mode.stopped_by_priority.as_ref().map(|c| c.id), Some(3));

        // 优先队列第一个买得起，第二个买不起且开启停止：买了第一个就停，不进入补齐
        let partial_stop = plan_affordable_champions(&champs, &[5, 3], true, true, 2000);
        let ids_partial: Vec<i32> = partial_stop.to_buy.iter().map(|c| c.id).collect();
        assert_eq!(ids_partial, vec![5]);
        assert_eq!(partial_stop.estimated_remaining, 650);
        assert_eq!(
            partial_stop.stopped_by_priority.as_ref().map(|c| c.id),
            Some(3)
        );
    }

    #[test]
    fn plans_priority_and_cheapest_fill_and_skips_owned() {
        let champs = vec![
            ChampionEntry {
                id: 1,
                name: "安妮".into(),
                tags: vec![],
                be_price: 225,
                original_price: 225,
                owned: false,
            },
            ChampionEntry {
                id: 2,
                name: "奥拉夫".into(),
                tags: vec![],
                be_price: 1575,
                original_price: 1575,
                owned: true,
            },
            ChampionEntry {
                id: 3,
                name: "亚索".into(),
                tags: vec![],
                be_price: 3150,
                original_price: 3150,
                owned: false,
            },
            ChampionEntry {
                id: 4,
                name: "盖伦".into(),
                tags: vec![],
                be_price: 225,
                original_price: 225,
                owned: false,
            },
        ];
        let with_fill = plan_champion_candidates(&champs, &[3, 2], true);
        let ids: Vec<i32> = with_fill.iter().map(|c| c.id).collect();
        assert_eq!(ids, vec![3, 1, 4]);

        let without_fill = plan_champion_candidates(&champs, &[3, 2], false);
        let ids_only: Vec<i32> = without_fill.iter().map(|c| c.id).collect();
        assert_eq!(ids_only, vec![3]);
    }

    #[test]
    fn loot_filters_dirty_tags_statstones_and_disenchant_recipes() {
        // 空 lootId 脏条目必须被全部拦截
        let mut dirty = sample_loot("  ", "SKIN_RENTAL", 13);
        dirty.disenchant_loot_name = "CURRENCY_cosmetic".into();
        dirty.disenchant_value = 270;
        assert!(!is_oe_disenchantable(&dirty));
        assert!(!is_be_disenchantable(&dirty));

        // nodisenchant 标签（大小写无关）拦截
        let mut locked = sample_loot("CHAMPION_RENTAL_1", "CHAMPION_RENTAL", 2);
        locked.disenchant_loot_name = "CURRENCY_champion".into();
        locked.disenchant_value = 90;
        locked.tags = vec!["NoDisenchant".into()];
        assert!(!is_be_disenchantable(&locked));

        // SUMMONERICON 排除 champie；普通图标保留
        let mut champie_icon = sample_loot("SUMMONERICON_100", "SUMMONERICON", 1);
        champie_icon.disenchant_loot_name = "CURRENCY_cosmetic".into();
        champie_icon.disenchant_value = 125;
        champie_icon.tags = vec!["champie".into()];
        assert!(!is_oe_disenchantable(&champie_icon));

        let mut normal_icon = sample_loot("SUMMONERICON_101", "SUMMONERICON", 1);
        normal_icon.disenchant_loot_name = "CURRENCY_cosmetic".into();
        normal_icon.disenchant_value = 125;
        assert!(is_oe_disenchantable(&normal_icon));

        // EMOTE 排除 norerolloutput
        let mut special_emote = sample_loot("EMOTE_1", "EMOTE", 1);
        special_emote.disenchant_loot_name = "CURRENCY_cosmetic".into();
        special_emote.disenchant_value = 175;
        special_emote.tags = vec!["noRerollOutput".into()];
        assert!(!is_oe_disenchantable(&special_emote));

        // STATSTONE_SHARD 永恒星碑碎片：skip_statstones 控制 & 配方直取/大小写兼容
        let mut statstone: LootItem = serde_json::from_str(
            r#"{
                "lootId": "STATSTONE_SHARD_666001",
                "type": "STATSTONE_SHARD",
                "count": 4,
                "disenchantLootName": "CURRENCY_cosmetic",
                "disenchantRecipeName": "STATSTONE_SHARD_DISENCHANT",
                "disenchantValue": 300,
                "tags": "eternals,series1",
                "displayCategories": "ETERNALS",
                "redeemableStatus": "NOT_REDEEMABLE"
            }"#,
        )
        .unwrap();
        assert_eq!(statstone.tags, vec!["eternals", "series1"]);
        assert!(is_oe_disenchantable_with_opts(&statstone, false));
        assert!(!is_oe_disenchantable_with_opts(&statstone, true));
        assert_eq!(
            resolve_direct_disenchant_recipe(&statstone),
            Some("STATSTONE_SHARD_DISENCHANT".into())
        );
        statstone.disenchant_recipe_name.clear();
        assert_eq!(
            select_disenchant_recipe(&[], "CURRENCY_cosmetic", &statstone.loot_id, &statstone.loot_type, true),
            Some("STATSTONE_SHARD_DISENCHANT".into())
        );
        assert_eq!(
            select_disenchant_recipe(&[], "CURRENCY_cosmetic", &statstone.loot_id, &statstone.loot_type, false),
            None
        );

        // 资产分类明细汇总核验
        let mut be_shard = sample_loot("CHAMPION_RENTAL_157", "CHAMPION_RENTAL", 3);
        be_shard.disenchant_loot_name = "CURRENCY_champion".into();
        be_shard.disenchant_value = 960;

        let mut be_perm = sample_loot("CHAMPION_1", "CHAMPION", 1);
        be_perm.disenchant_loot_name = "CURRENCY_champion".into();
        be_perm.disenchant_value = 225;

        let mut skin_shard = sample_loot("SKIN_RENTAL_1001", "SKIN_RENTAL", 2);
        skin_shard.disenchant_loot_name = "CURRENCY_cosmetic".into();
        skin_shard.disenchant_value = 270;

        let capsule = sample_loot("CHEST_128", "CHEST", 2);

        let sum = summarize_loot(&[
            dirty,
            locked,
            champie_icon,
            normal_icon,
            special_emote,
            statstone,
            be_shard,
            be_perm,
            skin_shard,
            capsule,
        ]);
        assert_eq!(sum.be_capsule_count, 2);
        assert_eq!(sum.be_shard_count, 3);
        assert_eq!(sum.be_perm_count, 1);
        assert_eq!(sum.be_loot_count, 4);
        assert_eq!(sum.be_expected_essence, 3 * 960 + 225);
        assert_eq!(sum.oe_skin_shard_count, 2);
        assert_eq!(sum.oe_statstone_count, 4);
        assert_eq!(sum.oe_other_count, 1);
        assert_eq!(sum.oe_loot_count, 7);
        assert_eq!(sum.oe_expected_essence, 2 * 270 + 4 * 300 + 125);
        assert_eq!(sum.oe_expected_essence_no_statstones, 2 * 270 + 125);
    }

    #[test]
    fn champion_capsule_whitelist_rejects_icons_and_skin_chests() {
        let mut icon_chest = sample_loot("CHEST_723", "CHEST", 1);
        icon_chest.localized_name = "神秘图标".into();
        assert!(!is_champion_capsule(&icon_chest));

        let mut hextech = sample_loot("CHEST_generic", "CHEST", 2);
        hextech.localized_name = "海克斯科技宝箱".into();
        assert!(!is_champion_capsule(&hextech));

        let empty_id_chest = sample_loot("", "CHEST", 1);
        assert!(!is_champion_capsule(&empty_id_chest));

        // 实机 CHEST_128 常见 localizedName / itemDesc 均为空，依赖白名单命中
        let champ_cap_blank = sample_loot("CHEST_128", "CHEST", 3);
        assert!(is_champion_capsule(&champ_cap_blank));

        let mut named_cap = sample_loot("CHEST_999", "CHEST", 1);
        named_cap.localized_name = "荣耀英雄胶囊".into();
        assert!(is_champion_capsule(&named_cap));
    }

    #[test]
    fn selects_keyless_open_forge_and_rejects_keyed_or_multi_quantity() {
        // 需钥匙的多槽宝箱 -> 拒绝
        let keyed_chest = vec![LootRecipe {
            recipe_name: "CHEST_generic_OPEN".into(),
            recipe_type: "OPEN".into(),
            outputs: vec![],
            slots: vec![
                LootRecipeSlot {
                    loot_ids: vec!["CHEST_generic".into()],
                    quantity: 1,
                },
                LootRecipeSlot {
                    loot_ids: vec!["MATERIAL_key".into()],
                    quantity: 1,
                },
            ],
        }];
        assert_eq!(
            select_keyless_open_recipe(&keyed_chest, "CHEST_generic"),
            None
        );

        // 单槽但 quantity > 1（多合一合成）-> 拒绝
        let multi_qty = vec![LootRecipe {
            recipe_name: "CHEST_128_MERGE_3".into(),
            recipe_type: "FORGE".into(),
            outputs: vec![],
            slots: vec![LootRecipeSlot {
                loot_ids: vec!["CHEST_128".into()],
                quantity: 3,
            }],
        }];
        assert_eq!(select_keyless_open_recipe(&multi_qty, "CHEST_128"), None);

        // 单槽无钥匙 FORGE 兼容
        let forge_cap = vec![LootRecipe {
            recipe_name: "CHEST_401_FORGE".into(),
            recipe_type: "FORGE".into(),
            outputs: vec![],
            slots: vec![LootRecipeSlot {
                loot_ids: vec!["CHEST_401".into()],
                quantity: 1,
            }],
        }];
        assert_eq!(
            select_keyless_open_recipe(&forge_cap, "CHEST_401"),
            Some("CHEST_401_FORGE".into())
        );

        // 同时存在 FORGE 和 OPEN 时优先选 OPEN
        let both = vec![
            LootRecipe {
                recipe_name: "CHEST_128_FORGE".into(),
                recipe_type: "FORGE".into(),
                outputs: vec![],
                slots: vec![LootRecipeSlot {
                    loot_ids: vec!["CHEST_128".into()],
                    quantity: 1,
                }],
            },
            LootRecipe {
                recipe_name: "CHEST_128_OPEN".into(),
                recipe_type: "OPEN".into(),
                outputs: vec![],
                slots: vec![LootRecipeSlot {
                    loot_ids: vec!["CHEST_128".into()],
                    quantity: 1,
                }],
            },
        ];
        assert_eq!(
            select_keyless_open_recipe(&both, "CHEST_128"),
            Some("CHEST_128_OPEN".into())
        );

        // 大小写无关匹配 DISENCHANT 配方
        let skin_recipes = vec![
            LootRecipe {
                recipe_name: "SKIN_upgrade".into(),
                recipe_type: "UPGRADE".into(),
                outputs: vec![],
                slots: vec![],
            },
            LootRecipe {
                recipe_name: "SKIN_RENTAL_disenchant".into(),
                recipe_type: "disenchant".into(),
                outputs: vec![LootRecipeOutput {
                    loot_name: "CURRENCY_cosmetic".into(),
                }],
                slots: vec![],
            },
        ];
        assert_eq!(
            select_disenchant_recipe(
                &skin_recipes,
                "CURRENCY_cosmetic",
                "SKIN_RENTAL_1001",
                "SKIN_RENTAL",
                false
            ),
            Some("SKIN_RENTAL_disenchant".into())
        );
    }

    #[test]
    fn catalog_deserialization_handles_nulls_and_top_level_sale_prices() {
        let raw = r#"[
            {"itemId": 60004, "active": false, "name": "卡牌大师", "tags": null, "owned": false, "prices": null},
            {"itemId": 1, "active": true, "name": "黑暗之女 安妮", "tags": ["mage"], "owned": false, "prices": [{"currency": "IP", "cost": 450, "sale": null}], "sale": {"cost": 225, "currency": "IP"}},
            {"itemId": 157, "active": true, "name": "疾风剑豪 亚索", "tags": ["fighter"], "owned": false, "prices": [{"currency": "IP", "cost": 3150, "sale": null}], "sale": {"prices": [{"currency": "IP", "cost": 1575}]}},
            {"itemId": 64, "active": true, "name": "盲僧 李青", "tags": ["fighter"], "owned": false, "prices": [{"currency": "IP", "cost": 1350, "sale": {"cost": 900}}]}
        ]"#;
        let items: Vec<CatalogChampionItem> = serde_json::from_str(raw).unwrap();
        let parsed = parse_catalog_champions(items);
        assert_eq!(parsed.len(), 3);
        let by_id: HashMap<i32, &ChampionEntry> = parsed.iter().map(|c| (c.id, c)).collect();
        assert_eq!(by_id[&1].be_price, 225);
        assert_eq!(by_id[&1].original_price, 450);
        assert_eq!(by_id[&157].be_price, 1575);
        assert_eq!(by_id[&157].original_price, 3150);
        assert_eq!(by_id[&64].be_price, 900);
        assert_eq!(by_id[&64].original_price, 1350);
    }

    #[test]
    fn config_cache_update_preserves_concurrent_priority_and_strategy() {
        let dir =
            std::env::temp_dir().join(format!("gameready-lol-tools-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("lol_tools.json");

        // 初始配置
        let initial = LolToolsConfig {
            priority_champions: normalize_priority_ids(vec![157, 64, 157, 0]),
            fill_cheapest_after_priority: false,
            stop_on_unaffordable_priority: false,
            champions_cache: vec![CachedChampion {
                id: 157,
                name: "疾风剑豪 亚索".into(),
                tags: vec!["亚索".into()],
                be_price: 1575,
            }],
        };
        save_config_to(&path, &initial).unwrap();

        // 模拟快照请求期间用户并发修改了优先队列和策略开关
        update_config_at(&path, |cfg| {
            cfg.priority_champions = vec![1, 157];
            cfg.fill_cheapest_after_priority = true;
            cfg.stop_on_unaffordable_priority = true;
        })
        .unwrap();

        // 随后快照仅更新 champions_cache，绝不能覆写用户刚保存的优先队列与策略开关
        let updated = update_champions_cache_at(
            &path,
            vec![
                CachedChampion {
                    id: 1,
                    name: "黑暗之女 安妮".into(),
                    tags: vec!["mage".into()],
                    be_price: 450,
                },
                CachedChampion {
                    id: 157,
                    name: "疾风剑豪 亚索".into(),
                    tags: vec!["fighter".into()],
                    be_price: 1350,
                },
            ],
        )
        .unwrap();

        assert_eq!(updated.priority_champions, vec![1, 157]);
        assert!(updated.fill_cheapest_after_priority);
        assert!(updated.stop_on_unaffordable_priority);
        assert_eq!(updated.champions_cache.len(), 2);

        let reloaded = load_config_from(&path);
        assert_eq!(reloaded.priority_champions, vec![1, 157]);
        assert!(reloaded.stop_on_unaffordable_priority);
        assert_eq!(reloaded.champions_cache, updated.champions_cache);

        // 验证可选策略参数为 None 时保留原值，Some(false) 时更新
        update_config_at(&path, |cfg| {
            cfg.priority_champions = normalize_priority_ids(vec![157]);
            cfg.fill_cheapest_after_priority = false;
            let opt: Option<bool> = None;
            if let Some(v) = opt {
                cfg.stop_on_unaffordable_priority = v;
            }
        })
        .unwrap();
        assert!(load_config_from(&path).stop_on_unaffordable_priority);

        // 验证旧版 JSON（缺少 stop_on_unaffordable_priority 字段）兼容反序列化
        let legacy: LolToolsConfig =
            serde_json::from_str(r#"{"priority_champions":[1,2],"fill_cheapest_after_priority":true}"#)
                .unwrap();
        assert_eq!(legacy.priority_champions, vec![1, 2]);
        assert!(!legacy.stop_on_unaffordable_priority);

        // 验证 failure_reasons 上限最多保留 5 条
        let mut reasons = Vec::new();
        for i in 1..=8 {
            push_failure_reason(&mut reasons, format!("错误 {i}"));
        }
        assert_eq!(reasons.len(), 5);
        assert_eq!(reasons[0], "错误 1");
        assert_eq!(reasons[4], "错误 5");

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn mutex_helper_recovers_from_poisoned_lock() {
        let m = std::sync::Arc::new(Mutex::new(42u32));
        let m2 = m.clone();
        let _ = std::thread::spawn(move || {
            let mut g = m2.lock().unwrap();
            *g = 99;
            panic!("intentional poison");
        })
        .join();
        assert!(m.lock().is_err());
        assert_eq!(*lock_mutex(&m), 99);
    }

    #[test]
    fn cancel_notify_interrupts_sleep_and_in_flight_future_immediately() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        rt.block_on(async {
            TASK_CANCEL.store(false, Ordering::SeqCst);
            let start = Instant::now();
            let trigger = tokio::spawn(async {
                tokio::time::sleep(Duration::from_millis(30)).await;
                TASK_CANCEL.store(true, Ordering::SeqCst);
                TASK_CANCEL_NOTIFY.notify_waiters();
            });
            let cancelled = sleep_cancelable(Duration::from_secs(10)).await;
            let _ = trigger.await;
            assert!(cancelled);
            assert!(start.elapsed() < Duration::from_secs(1));

            // 已被取消状态下 run_cancelable 应立即返回 None
            let res = run_cancelable(async {
                tokio::time::sleep(Duration::from_secs(10)).await;
                123
            })
            .await;
            assert_eq!(res, None);
            TASK_CANCEL.store(false, Ordering::SeqCst);
        });
    }

    #[test]
    fn config_persistence_creates_backup_recovers_corruption_and_handles_bom() {
        let dir =
            std::env::temp_dir().join(format!("gameready-lol-tools-persist-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("lol_tools.json");
        let bak = backup_config_path(&path);

        let expected_order = vec![67, 85, 119, 126, 110, 498];
        let cfg = LolToolsConfig {
            priority_champions: expected_order.clone(),
            fill_cheapest_after_priority: false,
            stop_on_unaffordable_priority: true,
            champions_cache: vec![CachedChampion {
                id: 67,
                name: "暗夜猎手 薇恩".into(),
                tags: vec!["marksman".into()],
                be_price: 3150,
            }],
        };
        save_config_to(&path, &cfg).unwrap();
        assert!(path.exists());
        assert!(bak.exists());

        // 1. 多次读取必须保持精确顺序
        for _ in 0..3 {
            let loaded = load_config_checked(&path).unwrap();
            assert_eq!(loaded.priority_champions, expected_order);
            assert!(!loaded.fill_cheapest_after_priority);
            assert!(loaded.stop_on_unaffordable_priority);
        }

        // 2. 模拟主文件异常截断/0 字节损坏：应自动从 .bak 恢复并写回主文件
        fs::write(&path, b"").unwrap();
        let recovered = load_config_checked(&path).unwrap();
        assert_eq!(recovered.priority_champions, expected_order);
        assert!(corrupt_config_path(&path).exists());
        assert_eq!(
            parse_config_bytes(&fs::read(&path).unwrap())
                .unwrap()
                .priority_champions,
            expected_order
        );

        // 3. 模拟主文件被删除：从 .bak 恢复
        fs::remove_file(&path).unwrap();
        let recovered_missing = load_config_checked(&path).unwrap();
        assert_eq!(recovered_missing.priority_champions, expected_order);
        assert!(path.exists());

        // 4. 模拟主文件与 .bak 均损坏：update_champions_cache_at 必须返回 Err 且保留主文件不被空队列覆写
        let broken_payload = br#"{"priority_champions":[67,85],"broken"#;
        fs::write(&path, broken_payload).unwrap();
        fs::write(&bak, b"{corrupt").unwrap();
        let cache_res = update_champions_cache_at(
            &path,
            vec![CachedChampion {
                id: 1,
                name: "黑暗之女 安妮".into(),
                tags: vec![],
                be_price: 450,
            }],
        );
        assert!(cache_res.is_err());
        assert_eq!(fs::read(&path).unwrap(), broken_payload);

        // 5. 带 UTF-8 BOM 的配置文件应正常解析不丢失队列
        let _ = fs::remove_file(&bak);
        let json_bytes = serde_json::to_vec_pretty(&cfg).unwrap();
        let mut with_bom = vec![0xEF, 0xBB, 0xBF];
        with_bom.extend_from_slice(&json_bytes);
        fs::write(&path, &with_bom).unwrap();
        let bom_loaded = load_config_checked(&path).unwrap();
        assert_eq!(bom_loaded.priority_champions, expected_order);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn parses_icon_champion_id_and_validates_png_header() {
        assert_eq!(parse_icon_champion_id("/119.png"), Some(119));
        assert_eq!(parse_icon_champion_id("/1"), Some(1));
        assert_eq!(parse_icon_champion_id("/910.png"), Some(910));

        assert_eq!(parse_icon_champion_id("/0.png"), None);
        assert_eq!(parse_icon_champion_id("/-5.png"), None);
        assert_eq!(parse_icon_champion_id("/../1.png"), None);
        assert_eq!(parse_icon_champion_id("/sub/1.png"), None);
        assert_eq!(parse_icon_champion_id("/abc.png"), None);
        assert_eq!(parse_icon_champion_id("/"), None);
        assert_eq!(parse_icon_champion_id(""), None);
        assert_eq!(parse_icon_champion_id("/119.jpg"), None);

        assert!(is_valid_png(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00]));
        assert!(!is_valid_png(&[0x89, 0x50, 0x4E, 0x47]));
        assert!(!is_valid_png(b"<html>404</html>"));
        assert!(!is_valid_png(&[]));
    }

    #[test]
    fn ambiguous_2xx_purchase_body_requires_wallet_check_and_offline_cache_works() {
        assert_eq!(
            evaluate_purchase_response(200, "{}"),
            PurchaseEvalOutcome::EmptyTransactions { use_rms: false }
        );
        assert_eq!(
            evaluate_purchase_response(200, ""),
            PurchaseEvalOutcome::EmptyTransactions { use_rms: false }
        );
        assert_eq!(
            evaluate_purchase_response(200, "not-json"),
            PurchaseEvalOutcome::EmptyTransactions { use_rms: false }
        );
        assert_eq!(
            evaluate_purchase_response(200, r#"{"useRMSConfirmation":true}"#),
            PurchaseEvalOutcome::EmptyTransactions { use_rms: true }
        );

        clear_lcu_creds_cache();
        assert!(!is_lcu_offline_cached());
        mark_lcu_offline();
        assert!(is_lcu_offline_cached());
        clear_lcu_creds_cache();
        assert!(!is_lcu_offline_cached());
    }

    #[test]
    fn client_error_disenchant_status_context_menu_and_summary_work() {
        // 1. HTTP 500 [RPC_ERROR]: ... CLIENT_ERROR 必须判为 Rejected（不退避重试）且文案可读，同时保留原始明细
        let body = r#"{"errorCode":"RPC_ERROR","message":"Unexpected status in ProcessPlayerLootUpdateResponse: CLIENT_ERROR (RPC_ERROR)"}"#;
        let err = evaluate_craft_http_response(500, body).unwrap_err();
        assert_eq!(err.kind, LcuErrorKind::Rejected);
        assert_eq!(err.status, Some(500));
        assert_eq!(err.error_code.as_deref(), Some("RPC_ERROR"));
        assert!(err.message.contains("客户端拒绝"));
        let log_txt = err.log_detail(31, 1);
        assert!(log_txt.contains("CLIENT_ERROR"));

        // 2. CANNOT_DISENCHANT 等状态字段必须在过滤层拦截
        let mut cannot = sample_loot("CHAMPION_RENTAL_777", "CHAMPION_RENTAL", 1);
        cannot.disenchant_loot_name = "CURRENCY_champion".into();
        cannot.disenchant_value = 630;
        cannot.disenchant_status = "CANNOT_DISENCHANT".into();
        assert!(!is_be_disenchantable(&cannot));

        let mut ok_item = sample_loot("CHAMPION_RENTAL_777", "CHAMPION_RENTAL", 1);
        ok_item.disenchant_loot_name = "CURRENCY_champion".into();
        ok_item.disenchant_value = 630;
        ok_item.disenchant_recipe_name = "CHAMPION_RENTAL_disenchant".into();
        ok_item.disenchant_status = "CAN_DISENCHANT".into();
        assert!(is_be_disenchantable(&ok_item));

        // 3. context-menu 启用项优先，同时保留不同备用配方
        let enabled_menu = vec![LootContextMenuItem {
            action_type: "DISENCHANT".into(),
            recipe_name: "CHAMPION_RENTAL_disenchant_v2".into(),
            enabled: true,
            essence_type: "CURRENCY_champion".into(),
            ..Default::default()
        }];
        let plan = resolve_disenchant_plan(&ok_item, "CURRENCY_champion", Some(&enabled_menu), None);
        assert_eq!(
            plan,
            DisenchantResolution::Ready {
                primary: "CHAMPION_RENTAL_disenchant_v2".into(),
                fallbacks: vec!["CHAMPION_RENTAL_disenchant".into()],
            }
        );

        // 4. context-menu 存在 DISENCHANT 但 disabled -> NotDisenchantable
        let disabled_menu = vec![LootContextMenuItem {
            action_type: "DISENCHANT".into(),
            recipe_name: "CHAMPION_RENTAL_disenchant".into(),
            enabled: false,
            ..Default::default()
        }];
        assert!(matches!(
            resolve_disenchant_plan(&ok_item, "CURRENCY_champion", Some(&disabled_menu), None),
            DisenchantResolution::NotDisenchantable(_)
        ));

        // 5. context-menu 非空但不含 DISENCHANT -> NotDisenchantable
        let no_disenchant_menu = vec![LootContextMenuItem {
            action_type: "UPGRADE".into(),
            recipe_name: "CHAMPION_upgrade".into(),
            enabled: true,
            ..Default::default()
        }];
        assert!(matches!(
            resolve_disenchant_plan(&ok_item, "CURRENCY_champion", Some(&no_disenchant_menu), None),
            DisenchantResolution::NotDisenchantable(_)
        ));

        // 6. recipes 返回 200 空列表时不得凭空拼接 {type}_disenchant
        assert!(matches!(
            resolve_disenchant_plan(&ok_item, "CURRENCY_champion", None, Some(&[])),
            DisenchantResolution::NotDisenchantable(_)
        ));

        // 7. 拦截多槽 DISENCHANT 配方
        let multi_slot = vec![LootRecipe {
            recipe_name: "CHAMPION_RENTAL_multi_disenchant".into(),
            recipe_type: "DISENCHANT".into(),
            outputs: vec![LootRecipeOutput {
                loot_name: "CURRENCY_champion".into(),
            }],
            slots: vec![
                LootRecipeSlot {
                    loot_ids: vec!["CHAMPION_RENTAL_777".into()],
                    quantity: 1,
                },
                LootRecipeSlot {
                    loot_ids: vec!["MATERIAL_key".into()],
                    quantity: 1,
                },
            ],
        }];
        assert_eq!(
            select_disenchant_recipe(
                &multi_slot,
                "CURRENCY_champion",
                "CHAMPION_RENTAL_777",
                "CHAMPION_RENTAL",
                false
            ),
            None
        );

        // 8. 双接口均不可用时才退回 disenchantRecipeName / 类型兜底
        assert!(matches!(
            resolve_disenchant_plan(&ok_item, "CURRENCY_champion", None, None),
            DisenchantResolution::Ready { .. }
        ));

        // 9. 精简汇总文案不再输出“开启胶囊 0 个，分解 0 件，实际 +0 蓝精萃”
        let all_fail = build_disenchant_summary(
            "蓝精萃",
            "空",
            0,
            0,
            0,
            0,
            1,
            "实际 +0",
            "，当前蓝精萃 6080",
            false,
            None,
        );
        assert_eq!(all_fail, "分解失败：共 1 件未能分解，当前蓝精萃 6080");
        assert!(!all_fail.contains("开启胶囊 0"));
        assert!(!all_fail.contains("+0"));
    }
}
