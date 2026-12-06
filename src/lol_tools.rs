use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize};
use sysinfo::{ProcessRefreshKind, RefreshKind, System, UpdateKind};
use tauri::{AppHandle, Emitter};

const REQUEST_DELAY: Duration = Duration::from_millis(300);
const CAPSULE_SETTLE_DELAY: Duration = Duration::from_millis(450);

static TASK_RUNNING: AtomicBool = AtomicBool::new(false);
static TASK_CANCEL: AtomicBool = AtomicBool::new(false);
static TASK_STATE: LazyLock<Mutex<Option<LolToolProgress>>> = LazyLock::new(|| Mutex::new(None));
static CONFIG_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));
static LCU_HTTP: LazyLock<Result<reqwest::Client, String>> = LazyLock::new(|| {
    reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .no_proxy()
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|e| format!("创建本地客户端连接失败：{e}"))
});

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
            champions_cache: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LolToolsSnapshot {
    pub client_connected: bool,
    pub client_error: Option<String>,
    pub blue_essence: Option<u64>,
    pub orange_essence: Option<u64>,
    pub champions: Vec<ChampionEntry>,
    pub priority_champions: Vec<i32>,
    pub fill_cheapest_after_priority: bool,
    pub be_loot_count: usize,
    pub be_capsule_count: usize,
    pub oe_loot_count: usize,
    pub running_task: Option<LolToolProgress>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LcuCredentials {
    pub port: u16,
    pub token: String,
}

fn null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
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
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LootItem {
    #[serde(default, deserialize_with = "null_default")]
    loot_id: String,
    #[serde(rename = "type", default, deserialize_with = "null_default")]
    loot_type: String,
    #[serde(default, deserialize_with = "null_default")]
    count: u32,
    #[serde(default, deserialize_with = "null_default")]
    disenchant_loot_name: String,
    #[serde(default, deserialize_with = "null_default")]
    disenchant_value: u64,
    #[serde(default, deserialize_with = "null_default")]
    localized_name: String,
    #[serde(default, deserialize_with = "null_default")]
    item_desc: String,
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

fn config_path() -> PathBuf {
    crate::data_dir().join("lol_tools.json")
}

fn load_config_from(path: &Path) -> LolToolsConfig {
    let Ok(bytes) = fs::read(path) else {
        return LolToolsConfig::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn save_config_to(path: &Path, cfg: &LolToolsConfig) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(cfg).map_err(|e| format!("序列化 LOL 工具配置失败：{e}"))?;
    crate::atomic_write(path, &bytes, false).map_err(|e| format!("保存 LOL 工具配置失败：{e}"))
}

fn load_config() -> LolToolsConfig {
    let _guard = CONFIG_LOCK.lock().unwrap();
    load_config_from(&config_path())
}

fn save_config(cfg: &LolToolsConfig) -> Result<(), String> {
    let _guard = CONFIG_LOCK.lock().unwrap();
    save_config_to(&config_path(), cfg)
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
        let trimmed = arg.trim_matches('"');
        if let Some(v) = trimmed.strip_prefix("--app-port=") {
            port = v.parse::<u16>().ok();
        } else if let Some(v) = trimmed.strip_prefix("--remoting-auth-token=") {
            if !v.is_empty() {
                token = Some(v.to_string());
            }
        }
    }
    Some(LcuCredentials {
        port: port?,
        token: token?,
    })
}

pub fn parse_lockfile(content: &str) -> Option<LcuCredentials> {
    let parts: Vec<&str> = content.trim().split(':').collect();
    if parts.len() < 5 {
        return None;
    }
    let port = parts[2].parse::<u16>().ok()?;
    let token = parts[3].trim();
    if token.is_empty() {
        return None;
    }
    Some(LcuCredentials {
        port,
        token: token.to_string(),
    })
}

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
    let mut sys = System::new_with_specifics(
        RefreshKind::new().with_processes(ProcessRefreshKind::new().with_cmd(UpdateKind::Always)),
    );
    sys.refresh_processes_specifics(ProcessRefreshKind::new().with_cmd(UpdateKind::Always));
    for proc in sys.processes().values() {
        if proc.name().eq_ignore_ascii_case("leagueclientux.exe") {
            let args: Vec<String> = proc.cmd().iter().map(|s| s.to_string()).collect();
            if let Some(creds) = parse_lcu_args(&args) {
                return Some(creds);
            }
        }
    }
    // 兜底：若命令行未获取到，尝试读取已配置 LOL 目录下的 LeagueClient\lockfile
    let settings = crate::load_settings();
    if let Some(root) = settings.lol_root {
        let root = PathBuf::from(root);
        for cand in [root.join("LeagueClient").join("lockfile"), root.join("lockfile")] {
            if let Ok(text) = fs::read_to_string(&cand) {
                if let Some(creds) = parse_lockfile(&text) {
                    return Some(creds);
                }
            }
        }
    }
    None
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

struct LcuClient {
    http: reqwest::Client,
    base: String,
    auth: String,
}

impl LcuClient {
    fn connect() -> Result<Self, String> {
        let creds = discover_lcu().ok_or_else(|| "未检测到已登录的 LOL 客户端（LeagueClientUx.exe）".to_string())?;
        let http = LCU_HTTP.as_ref().map_err(|e| e.clone())?.clone();
        let auth = format!("Basic {}", base64_encode(format!("riot:{}", creds.token).as_bytes()));
        Ok(Self {
            http,
            base: format!("https://127.0.0.1:{}", creds.port),
            auth,
        })
    }

    async fn get_json<T: for<'de> Deserialize<'de>>(&self, path: &str) -> Result<T, String> {
        let resp = self
            .http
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
            return Err(format!("LCU 返回 HTTP {}（{path}）：{}", status.as_u16(), body.trim()));
        }
        serde_json::from_slice(&bytes).map_err(|e| format!("解析 LCU 数据失败（{path}）：{e}"))
    }

    async fn post_json<B: Serialize + ?Sized>(&self, path: &str, body: &B) -> Result<String, String> {
        let payload = serde_json::to_vec(body).map_err(|e| format!("序列化 LCU 请求失败（{path}）：{e}"))?;
        let resp = self
            .http
            .post(format!("{}{}", self.base, path))
            .header("Authorization", &self.auth)
            .header("Content-Type", "application/json")
            .body(payload)
            .send()
            .await
            .map_err(|e| format!("提交 LCU 请求失败（{path}）：{e}"))?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!("HTTP {}：{}", status.as_u16(), text.trim()));
        }
        Ok(text)
    }

    async fn wallet_be(&self) -> Result<u64, String> {
        let v: serde_json::Value = self.get_json("/lol-inventory/v1/wallet/lol_blue_essence").await?;
        v.get("lol_blue_essence")
            .and_then(|n| n.as_u64())
            .ok_or_else(|| "无法读取蓝色精萃余额".to_string())
    }

    async fn wallet_oe(&self) -> Result<u64, String> {
        let v: serde_json::Value = self.get_json("/lol-inventory/v1/wallet/lol_orange_essence").await?;
        v.get("lol_orange_essence")
            .and_then(|n| n.as_u64())
            .ok_or_else(|| "无法读取橙色精萃余额".to_string())
    }

    async fn catalog_champions(&self) -> Result<Vec<ChampionEntry>, String> {
        let items: Vec<CatalogChampionItem> = self.get_json("/lol-catalog/v1/items/CHAMPION").await?;
        Ok(parse_catalog_champions(items))
    }

    async fn player_loot(&self) -> Result<Vec<LootItem>, String> {
        self.get_json("/lol-loot/v1/player-loot").await
    }

    async fn loot_recipes(&self, loot_id: &str) -> Result<Vec<LootRecipe>, String> {
        self.get_json(&format!("/lol-loot/v1/recipes/initial-item/{loot_id}")).await
    }

    /// 强制仅使用蓝色精萃（currencyType = "IP"）购买单个英雄，绝不触碰点券（RP）。
    async fn buy_champion_be(&self, champ: &ChampionEntry) -> Result<(), String> {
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
        self.post_json("/lol-purchase-widget/v2/purchaseItems", &payload).await?;
        Ok(())
    }

    async fn craft_loot(&self, recipe_name: &str, loot_id: &str, repeat: u32) -> Result<(), String> {
        let path = format!("/lol-loot/v1/recipes/{recipe_name}/craft?repeat={repeat}");
        let body = vec![loot_id];
        self.post_json(&path, &body).await?;
        Ok(())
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
        let effective = ip
            .sale
            .as_ref()
            .and_then(|s| s.cost)
            .filter(|&c| c > 0)
            .unwrap_or(ip.cost);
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

/// 严格白名单识别“英雄胶囊 / 升级英雄魔法引擎”，绝不误开皮肤宝箱、神秘图标、海克斯宝箱或活动法球。
fn is_champion_capsule(item: &LootItem) -> bool {
    if item.count == 0 || !item.loot_type.eq_ignore_ascii_case("CHEST") {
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
    if KNOWN_CHAMPION_CAPSULE_IDS
        .iter()
        .any(|id| item.loot_id.eq_ignore_ascii_case(id))
    {
        return true;
    }
    let text = format!("{} {}", item.localized_name, item.item_desc);
    let lower = text.to_lowercase();
    let forbidden = [
        "皮肤", "图标", "守卫", "表情", "法球", "海克斯", "杰作", "至臻", "神话",
        "skin", "icon", "ward", "emote", "orb", "hextech", "masterwork", "eternal", "永恒星碑",
    ];
    if forbidden.iter().any(|kw| lower.contains(kw)) {
        return false;
    }
    let allowed = ["英雄魔法引擎", "英雄胶囊", "champion capsule"];
    allowed.iter().any(|kw| lower.contains(kw))
}

fn is_be_disenchantable(item: &LootItem) -> bool {
    item.count > 0 && item.disenchant_value > 0 && item.disenchant_loot_name == "CURRENCY_champion"
}

fn is_oe_disenchantable(item: &LootItem) -> bool {
    item.count > 0 && item.disenchant_value > 0 && item.disenchant_loot_name == "CURRENCY_cosmetic"
}

fn plan_champion_candidates(
    champions: &[ChampionEntry],
    priority_ids: &[i32],
    fill_cheapest: bool,
) -> Vec<ChampionEntry> {
    let by_id: HashMap<i32, &ChampionEntry> = champions.iter().map(|c| (c.id, c)).collect();
    let mut picked = HashSet::new();
    let mut plan = Vec::new();
    for &id in priority_ids {
        if let Some(&champ) = by_id.get(&id) {
            if !champ.owned && picked.insert(id) {
                plan.push(champ.clone());
            }
        }
    }
    if fill_cheapest {
        let mut rest: Vec<ChampionEntry> = champions
            .iter()
            .filter(|c| !c.owned && !picked.contains(&c.id))
            .cloned()
            .collect();
        rest.sort_by(|a, b| a.be_price.cmp(&b.be_price).then_with(|| a.id.cmp(&b.id)));
        plan.extend(rest);
    }
    plan
}

fn select_disenchant_recipe(recipes: &[LootRecipe], target_currency: &str, fallback_type: &str) -> Option<String> {
    if let Some(r) = recipes.iter().find(|r| {
        r.recipe_type.eq_ignore_ascii_case("DISENCHANT")
            && r.outputs.iter().any(|o| o.loot_name == target_currency)
    }) {
        return Some(r.recipe_name.clone());
    }
    if let Some(r) = recipes
        .iter()
        .find(|r| r.recipe_type.eq_ignore_ascii_case("DISENCHANT"))
    {
        return Some(r.recipe_name.clone());
    }
    if !fallback_type.is_empty() {
        return Some(format!("{fallback_type}_disenchant"));
    }
    None
}

fn select_keyless_open_recipe(recipes: &[LootRecipe], loot_id: &str) -> Option<String> {
    recipes
        .iter()
        .find(|r| {
            r.recipe_type.eq_ignore_ascii_case("OPEN")
                && r.slots.len() == 1
                && (r.slots[0].loot_ids.is_empty()
                    || r.slots[0].loot_ids.iter().any(|id| id == loot_id))
        })
        .map(|r| r.recipe_name.clone())
}

fn publish_progress(app: &AppHandle, progress: LolToolProgress) {
    *TASK_STATE.lock().unwrap() = if progress.running {
        Some(progress.clone())
    } else {
        None
    };
    let _ = app.emit("lol-tools-progress", &progress);
}

fn begin_task(task: &str) -> Result<(), String> {
    if TASK_RUNNING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("已有 LOL 自动化任务正在运行，请等待完成或先点击停止".to_string());
    }
    TASK_CANCEL.store(false, Ordering::SeqCst);
    let initial = LolToolProgress {
        task: task.to_string(),
        running: true,
        done: 0,
        total: 0,
        succeeded: 0,
        failed: 0,
        essence_delta: 0,
        message: "正在连接 LOL 客户端…".to_string(),
        finished: false,
        cancelled: false,
    };
    *TASK_STATE.lock().unwrap() = Some(initial);
    Ok(())
}

struct TaskGuard;
impl Drop for TaskGuard {
    fn drop(&mut self) {
        TASK_RUNNING.store(false, Ordering::SeqCst);
        *TASK_STATE.lock().unwrap() = None;
    }
}

async fn sleep_cancelable(dur: Duration) -> bool {
    let step = Duration::from_millis(50);
    let mut elapsed = Duration::ZERO;
    while elapsed < dur {
        if TASK_CANCEL.load(Ordering::SeqCst) {
            return true;
        }
        let next = (dur - elapsed).min(step);
        tokio::time::sleep(next).await;
        elapsed += next;
    }
    TASK_CANCEL.load(Ordering::SeqCst)
}

#[tauri::command]
pub async fn lol_tools_snapshot() -> Result<LolToolsSnapshot, String> {
    let mut cfg = load_config();
    let running_task = TASK_STATE.lock().unwrap().clone();
    let Ok(client) = LcuClient::connect() else {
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
        return Ok(LolToolsSnapshot {
            client_connected: false,
            client_error: Some("未检测到运行中的 LOL 客户端".to_string()),
            blue_essence: None,
            orange_essence: None,
            champions,
            priority_champions: cfg.priority_champions,
            fill_cheapest_after_priority: cfg.fill_cheapest_after_priority,
            be_loot_count: 0,
            be_capsule_count: 0,
            oe_loot_count: 0,
            running_task,
        });
    };

    let blue_essence = client.wallet_be().await.ok();
    let orange_essence = client.wallet_oe().await.ok();
    let (champions, client_error) = match client.catalog_champions().await {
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
            if new_cache != cfg.champions_cache && !new_cache.is_empty() {
                cfg.champions_cache = new_cache;
                let _ = save_config(&cfg);
            }
            (list, None)
        }
        Err(e) => {
            let fallback = cfg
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
            (fallback, Some(e))
        }
    };

    let (be_loot_count, be_capsule_count, oe_loot_count) = match client.player_loot().await {
        Ok(loot) => {
            let be_items: usize = loot
                .iter()
                .filter(|i| is_be_disenchantable(i))
                .map(|i| i.count as usize)
                .sum();
            let capsules: usize = loot
                .iter()
                .filter(|i| is_champion_capsule(i))
                .map(|i| i.count as usize)
                .sum();
            let oe_items: usize = loot
                .iter()
                .filter(|i| is_oe_disenchantable(i))
                .map(|i| i.count as usize)
                .sum();
            (be_items, capsules, oe_items)
        }
        Err(_) => (0, 0, 0),
    };

    let lobby_ready = blue_essence.is_some() || client_error.is_none();
    let final_error = if !lobby_ready {
        Some("LOL 客户端尚未进入大厅，请登录完成后点击刷新".to_string())
    } else {
        client_error
    };

    Ok(LolToolsSnapshot {
        client_connected: lobby_ready,
        client_error: final_error,
        blue_essence,
        orange_essence,
        champions,
        priority_champions: cfg.priority_champions,
        fill_cheapest_after_priority: cfg.fill_cheapest_after_priority,
        be_loot_count,
        be_capsule_count,
        oe_loot_count,
        running_task,
    })
}

#[tauri::command]
pub fn lol_tools_save_config(
    priority_champions: Vec<i32>,
    fill_cheapest_after_priority: bool,
) -> Result<(), String> {
    let mut cfg = load_config();
    cfg.priority_champions = normalize_priority_ids(priority_champions);
    cfg.fill_cheapest_after_priority = fill_cheapest_after_priority;
    save_config(&cfg)
}

#[tauri::command]
pub fn lol_tools_stop() -> Result<(), String> {
    if TASK_RUNNING.load(Ordering::SeqCst) {
        TASK_CANCEL.store(true, Ordering::SeqCst);
    }
    Ok(())
}

#[tauri::command]
pub async fn lol_tools_buy_champions(app: AppHandle) -> Result<LolToolProgress, String> {
    begin_task("buy_champions")?;
    let _guard = TaskGuard;
    let cfg = load_config();
    let client = LcuClient::connect()?;
    let mut current_be = client.wallet_be().await?;
    let champions = client.catalog_champions().await?;
    let candidates = plan_champion_candidates(
        &champions,
        &cfg.priority_champions,
        cfg.fill_cheapest_after_priority,
    );
    let min_candidate_price = candidates.iter().map(|c| c.be_price).min();

    let total = candidates.len();
    let mut done = 0usize;
    let mut succeeded = 0usize;
    let mut failed = 0usize;
    let mut spent_be = 0u64;
    let mut bought_names: Vec<String> = Vec::new();
    let mut cancelled = false;

    publish_progress(
        &app,
        LolToolProgress {
            task: "buy_champions".into(),
            running: true,
            done: 0,
            total,
            succeeded: 0,
            failed: 0,
            essence_delta: 0,
            message: format!("开始购买英雄，当前蓝色精萃 {current_be}"),
            finished: false,
            cancelled: false,
        },
    );

    for champ in candidates {
        if TASK_CANCEL.load(Ordering::SeqCst) {
            cancelled = true;
            break;
        }
        done += 1;
        if champ.be_price > current_be {
            continue;
        }
        publish_progress(
            &app,
            LolToolProgress {
                task: "buy_champions".into(),
                running: true,
                done,
                total,
                succeeded,
                failed,
                essence_delta: -(spent_be as i64),
                message: format!("正在购买 {}（{} 蓝精萃）…", champ.name, champ.be_price),
                finished: false,
                cancelled: false,
            },
        );
        match client.buy_champion_be(&champ).await {
            Ok(()) => {
                succeeded += 1;
                spent_be += champ.be_price;
                current_be = current_be.saturating_sub(champ.be_price);
                bought_names.push(champ.name.clone());
            }
            Err(e) => {
                failed += 1;
                crate::log("lol", &format!("购买英雄失败：{}", champ.name), &e, false);
                if let Ok(actual) = client.wallet_be().await {
                    current_be = actual;
                }
            }
        }
        if sleep_cancelable(REQUEST_DELAY).await {
            cancelled = true;
            break;
        }
    }

    let final_be = client.wallet_be().await.unwrap_or(current_be);
    let summary = if cancelled {
        format!("已手动停止：购入 {succeeded} 个，失败 {failed} 个，消耗 {spent_be} 蓝精萃，剩余 {final_be}")
    } else if succeeded == 0 && failed == 0 {
        if cfg.priority_champions.is_empty() && !cfg.fill_cheapest_after_priority {
            "优先队列为空且未开启低价补齐，请先添加英雄或开启补齐开关".to_string()
        } else if total == 0 {
            "所有候选英雄均已拥有，无需购买".to_string()
        } else if let Some(min_price) = min_candidate_price {
            format!("当前蓝精萃 {final_be} 不足购买最便宜的候选英雄（需 {min_price} 蓝精萃）")
        } else {
            format!("无可购买英雄（当前蓝精萃 {final_be}）")
        }
    } else {
        format!("购买完成：购入 {succeeded} 个，失败 {failed} 个，消耗 {spent_be} 蓝精萃，剩余 {final_be}")
    };
    let log_detail = if bought_names.is_empty() {
        summary.clone()
    } else {
        format!("{summary}；已购：{}", bought_names.join("、"))
    };
    crate::log("lol", "自动买英雄", &log_detail, failed == 0);

    let result = LolToolProgress {
        task: "buy_champions".into(),
        running: false,
        done,
        total,
        succeeded,
        failed,
        essence_delta: -(spent_be as i64),
        message: summary,
        finished: true,
        cancelled,
    };
    publish_progress(&app, result.clone());
    Ok(result)
}

struct DisenchantStats {
    done: usize,
    total: usize,
    succeeded: usize,
    failed: usize,
    gained: u64,
    cancelled: bool,
}

fn loot_display_name(item: &LootItem) -> String {
    if !item.item_desc.is_empty() {
        item.item_desc.clone()
    } else if !item.localized_name.is_empty() {
        item.localized_name.clone()
    } else {
        item.loot_id.clone()
    }
}

async fn disenchant_items(
    client: &LcuClient,
    app: &AppHandle,
    task: &str,
    target_currency: &str,
    fail_prefix: &str,
    targets: Vec<LootItem>,
) -> DisenchantStats {
    let total = targets.len();
    let mut stats = DisenchantStats {
        done: 0,
        total,
        succeeded: 0,
        failed: 0,
        gained: 0,
        cancelled: false,
    };
    for item in targets {
        if TASK_CANCEL.load(Ordering::SeqCst) {
            stats.cancelled = true;
            break;
        }
        stats.done += 1;
        let label = loot_display_name(&item);
        publish_progress(
            app,
            LolToolProgress {
                task: task.into(),
                running: true,
                done: stats.done,
                total,
                succeeded: stats.succeeded,
                failed: stats.failed,
                essence_delta: stats.gained as i64,
                message: format!("正在分解 {label} ×{}…", item.count),
                finished: false,
                cancelled: false,
            },
        );
        let recipes = client.loot_recipes(&item.loot_id).await.unwrap_or_default();
        let Some(recipe_name) =
            select_disenchant_recipe(&recipes, target_currency, &item.loot_type)
        else {
            stats.failed += 1;
            crate::log("lol", &format!("分解失败（无可用配方）：{label}"), &item.loot_id, false);
            continue;
        };
        match client.craft_loot(&recipe_name, &item.loot_id, item.count).await {
            Ok(()) => {
                stats.succeeded += item.count as usize;
                stats.gained += item.disenchant_value * item.count as u64;
            }
            Err(e) => {
                stats.failed += 1;
                crate::log("lol", &format!("{fail_prefix}：{label}"), &e, false);
            }
        }
        if sleep_cancelable(REQUEST_DELAY).await {
            stats.cancelled = true;
            break;
        }
    }
    stats
}

#[tauri::command]
pub async fn lol_tools_disenchant_be(app: AppHandle) -> Result<LolToolProgress, String> {
    begin_task("disenchant_be")?;
    let _guard = TaskGuard;
    let client = LcuClient::connect()?;
    let mut loot = client.player_loot().await?;
    let mut opened_capsules = 0usize;
    let mut cap_failed = 0usize;
    let mut cancelled = false;

    // 最多 3 轮开启英雄胶囊，兼容荣耀英雄魔法引擎开出次级胶囊的情况
    for _round in 0..3 {
        if TASK_CANCEL.load(Ordering::SeqCst) {
            cancelled = true;
            break;
        }
        let capsules: Vec<LootItem> = loot
            .iter()
            .filter(|i| is_champion_capsule(i))
            .cloned()
            .collect();
        if capsules.is_empty() {
            break;
        }
        let cap_total: usize = capsules.iter().map(|c| c.count as usize).sum();
        publish_progress(
            &app,
            LolToolProgress {
                task: "disenchant_be".into(),
                running: true,
                done: 0,
                total: cap_total,
                succeeded: opened_capsules,
                failed: cap_failed,
                essence_delta: 0,
                message: format!("正在开启 {cap_total} 个英雄胶囊/魔法引擎…"),
                finished: false,
                cancelled: false,
            },
        );
        let mut opened_this_round = 0usize;
        for cap in &capsules {
            if TASK_CANCEL.load(Ordering::SeqCst) {
                cancelled = true;
                break;
            }
            let recipes = match client.loot_recipes(&cap.loot_id).await {
                Ok(r) => r,
                Err(e) => {
                    cap_failed += 1;
                    crate::log("lol", &format!("查询胶囊配方失败：{}", cap.loot_id), &e, false);
                    continue;
                }
            };
            let Some(recipe_name) = select_keyless_open_recipe(&recipes, &cap.loot_id) else {
                continue;
            };
            for _ in 0..cap.count {
                if TASK_CANCEL.load(Ordering::SeqCst) {
                    cancelled = true;
                    break;
                }
                match client.craft_loot(&recipe_name, &cap.loot_id, 1).await {
                    Ok(()) => {
                        opened_capsules += 1;
                        opened_this_round += 1;
                    }
                    Err(e) => {
                        cap_failed += 1;
                        crate::log("lol", &format!("开启英雄胶囊失败：{}", cap.loot_id), &e, false);
                    }
                }
                if sleep_cancelable(REQUEST_DELAY).await {
                    cancelled = true;
                    break;
                }
            }
        }
        if opened_this_round == 0 || cancelled {
            break;
        }
        if sleep_cancelable(CAPSULE_SETTLE_DELAY).await {
            cancelled = true;
            break;
        }
        if let Ok(refreshed) = client.player_loot().await {
            loot = refreshed;
        } else {
            break;
        }
    }

    let targets: Vec<LootItem> = loot
        .into_iter()
        .filter(|i| is_be_disenchantable(i))
        .collect();
    let stats = if cancelled {
        DisenchantStats {
            done: 0,
            total: targets.len(),
            succeeded: 0,
            failed: 0,
            gained: 0,
            cancelled: true,
        }
    } else {
        disenchant_items(
            &client,
            &app,
            "disenchant_be",
            "CURRENCY_champion",
            "分解蓝精萃战利品失败",
            targets,
        )
        .await
    };
    let total_failed = cap_failed + stats.failed;
    let final_cancelled = cancelled || stats.cancelled;

    let bal_suffix = client
        .wallet_be()
        .await
        .map(|v| format!("，当前蓝精萃 {v}"))
        .unwrap_or_default();
    let summary = if final_cancelled {
        format!("已手动停止：开启胶囊 {opened_capsules} 个，分解 {} 件，预计 +{} 蓝精萃，失败 {total_failed}{bal_suffix}", stats.succeeded, stats.gained)
    } else if opened_capsules == 0 && stats.succeeded == 0 && total_failed == 0 {
        "没有可开启的英雄胶囊或可分解为蓝色精萃的战利品".to_string()
    } else {
        format!("完成：开启胶囊 {opened_capsules} 个，分解 {} 件，预计 +{} 蓝精萃，失败 {total_failed}{bal_suffix}", stats.succeeded, stats.gained)
    };
    crate::log("lol", "一键转蓝色精萃", &summary, total_failed == 0);

    let result = LolToolProgress {
        task: "disenchant_be".into(),
        running: false,
        done: stats.done,
        total: stats.total,
        succeeded: stats.succeeded,
        failed: total_failed,
        essence_delta: stats.gained as i64,
        message: summary,
        finished: true,
        cancelled: final_cancelled,
    };
    publish_progress(&app, result.clone());
    Ok(result)
}

#[tauri::command]
pub async fn lol_tools_disenchant_oe(app: AppHandle) -> Result<LolToolProgress, String> {
    begin_task("disenchant_oe")?;
    let _guard = TaskGuard;
    let client = LcuClient::connect()?;
    let loot = client.player_loot().await?;
    let targets: Vec<LootItem> = loot
        .into_iter()
        .filter(|i| is_oe_disenchantable(i))
        .collect();
    let stats = disenchant_items(
        &client,
        &app,
        "disenchant_oe",
        "CURRENCY_cosmetic",
        "分解橙精萃战利品失败",
        targets,
    )
    .await;

    let bal_suffix = client
        .wallet_oe()
        .await
        .map(|v| format!("，当前橙精萃 {v}"))
        .unwrap_or_default();
    let summary = if stats.cancelled {
        format!("已手动停止：分解 {} 件，预计 +{} 橙精萃，失败 {}{bal_suffix}", stats.succeeded, stats.gained, stats.failed)
    } else if stats.succeeded == 0 && stats.failed == 0 {
        "没有可分解为橙色精萃的战利品".to_string()
    } else {
        format!("完成：分解 {} 件，预计 +{} 橙精萃，失败 {}{bal_suffix}", stats.succeeded, stats.gained, stats.failed)
    };
    crate::log("lol", "一键转橙色精萃", &summary, stats.failed == 0);

    let result = LolToolProgress {
        task: "disenchant_oe".into(),
        running: false,
        done: stats.done,
        total: stats.total,
        succeeded: stats.succeeded,
        failed: stats.failed,
        essence_delta: stats.gained as i64,
        message: summary,
        finished: true,
        cancelled: stats.cancelled,
    };
    publish_progress(&app, result.clone());
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lcu_cmdline_and_lockfile() {
        let args = vec![
            "LeagueClientUx.exe".into(),
            "--app-port=54321".into(),
            "--remoting-auth-token=abcXYZ_123".into(),
        ];
        assert_eq!(
            parse_lcu_args(&args),
            Some(LcuCredentials {
                port: 54321,
                token: "abcXYZ_123".into(),
            })
        );
        assert_eq!(
            parse_lockfile("LeagueClient:9999:54321:tok987:https"),
            Some(LcuCredentials {
                port: 54321,
                token: "tok987".into(),
            })
        );
        assert_eq!(base64_encode(b"riot:test"), "cmlvdDp0ZXN0");
    }

    #[test]
    fn plans_priority_and_cheapest_fill_and_skips_owned() {
        let champs = vec![
            ChampionEntry { id: 1, name: "安妮".into(), tags: vec![], be_price: 225, original_price: 225, owned: false },
            ChampionEntry { id: 2, name: "奥拉夫".into(), tags: vec![], be_price: 1575, original_price: 1575, owned: true },
            ChampionEntry { id: 3, name: "亚索".into(), tags: vec![], be_price: 3150, original_price: 3150, owned: false },
            ChampionEntry { id: 4, name: "盖伦".into(), tags: vec![], be_price: 225, original_price: 225, owned: false },
        ];
        let with_fill = plan_champion_candidates(&champs, &[3, 2], true);
        let ids: Vec<i32> = with_fill.iter().map(|c| c.id).collect();
        assert_eq!(ids, vec![3, 1, 4]);

        let without_fill = plan_champion_candidates(&champs, &[3, 2], false);
        let ids_only: Vec<i32> = without_fill.iter().map(|c| c.id).collect();
        assert_eq!(ids_only, vec![3]);
    }

    #[test]
    fn champion_capsule_whitelist_rejects_icons_and_skin_chests() {
        let icon_chest = LootItem {
            loot_id: "CHEST_723".into(),
            loot_type: "CHEST".into(),
            count: 1,
            disenchant_loot_name: "".into(),
            disenchant_value: 0,
            localized_name: "神秘图标".into(),
            item_desc: "".into(),
        };
        assert!(!is_champion_capsule(&icon_chest));

        let hextech = LootItem {
            loot_id: "CHEST_generic".into(),
            loot_type: "CHEST".into(),
            count: 2,
            disenchant_loot_name: "".into(),
            disenchant_value: 0,
            localized_name: "海克斯科技宝箱".into(),
            item_desc: "".into(),
        };
        assert!(!is_champion_capsule(&hextech));

        let champ_cap = LootItem {
            loot_id: "CHEST_128".into(),
            loot_type: "CHEST".into(),
            count: 3,
            disenchant_loot_name: "".into(),
            disenchant_value: 0,
            localized_name: "英雄魔法引擎".into(),
            item_desc: "".into(),
        };
        assert!(is_champion_capsule(&champ_cap));
    }

    #[test]
    fn selects_keyless_open_and_matching_disenchant_recipes() {
        let keyed_chest = vec![LootRecipe {
            recipe_name: "CHEST_generic_OPEN".into(),
            recipe_type: "OPEN".into(),
            outputs: vec![],
            slots: vec![
                LootRecipeSlot { loot_ids: vec!["CHEST_generic".into()] },
                LootRecipeSlot { loot_ids: vec!["MATERIAL_key".into()] },
            ],
        }];
        assert_eq!(select_keyless_open_recipe(&keyed_chest, "CHEST_generic"), None);

        let keyless_cap = vec![LootRecipe {
            recipe_name: "CHEST_128_OPEN".into(),
            recipe_type: "OPEN".into(),
            outputs: vec![],
            slots: vec![LootRecipeSlot { loot_ids: vec!["CHEST_128".into()] }],
        }];
        assert_eq!(
            select_keyless_open_recipe(&keyless_cap, "CHEST_128"),
            Some("CHEST_128_OPEN".into())
        );

        let skin_recipes = vec![
            LootRecipe {
                recipe_name: "SKIN_upgrade".into(),
                recipe_type: "UPGRADE".into(),
                outputs: vec![],
                slots: vec![],
            },
            LootRecipe {
                recipe_name: "SKIN_RENTAL_disenchant".into(),
                recipe_type: "DISENCHANT".into(),
                outputs: vec![LootRecipeOutput { loot_name: "CURRENCY_cosmetic".into() }],
                slots: vec![],
            },
        ];
        assert_eq!(
            select_disenchant_recipe(&skin_recipes, "CURRENCY_cosmetic", "SKIN_RENTAL"),
            Some("SKIN_RENTAL_disenchant".into())
        );
    }

    #[test]
    fn catalog_deserialization_tolerates_null_tags_and_prices() {
        let raw = r#"[
            {"itemId": 60004, "active": false, "name": "卡牌大师", "tags": null, "owned": false, "prices": null},
            {"itemId": 1, "active": true, "name": "黑暗之女 安妮", "tags": ["安妮"], "owned": false, "prices": [{"currency": "IP", "cost": 225, "sale": null}]}
        ]"#;
        let items: Vec<CatalogChampionItem> = serde_json::from_str(raw).unwrap();
        let parsed = parse_catalog_champions(items);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].id, 1);
        assert_eq!(parsed[0].be_price, 225);
    }

    #[test]
    fn config_roundtrip_persists_in_temp_dir() {
        let dir = std::env::temp_dir().join(format!("gameready-lol-tools-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("lol_tools.json");
        let cfg = LolToolsConfig {
            priority_champions: normalize_priority_ids(vec![157, 64, 157, 0]),
            fill_cheapest_after_priority: false,
            champions_cache: vec![CachedChampion {
                id: 157,
                name: "疾风剑豪 亚索".into(),
                tags: vec!["亚索".into()],
                be_price: 1575,
            }],
        };
        save_config_to(&path, &cfg).unwrap();
        let loaded = load_config_from(&path);
        assert_eq!(loaded.priority_champions, vec![157, 64]);
        assert!(!loaded.fill_cheapest_after_priority);
        assert_eq!(loaded.champions_cache, cfg.champions_cache);
        fs::remove_dir_all(&dir).unwrap();
    }
}
