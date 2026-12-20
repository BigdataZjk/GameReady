// Run with Playwright installed; uses an isolated headless Edge and mocked Tauri IPC.
// No Steam process, saved credentials, or real NAS is accessed.
const assert = require('node:assert/strict');
const path = require('node:path');
const { pathToFileURL } = require('node:url');
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');

(async () => {
  const browser = await chromium.launch({ channel: 'msedge', headless: true });
  try {
    const page = await browser.newPage({ viewport: { width: 480, height: 660 } });
    page.setDefaultTimeout(10000);
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    await page.addInitScript(() => {
      const listeners = {};
      const clone = value => structuredClone(value);
      const snapshot = {
        state_version: 1,
        config: { enabled: true, host: 'nas.example.test', port: 2022, username: 'fixture',
          password: 'fixture-nas-password', remote_path: '/backup/accounts.txt' },
        config_verified: true, inventory_error: null, status: 'pending', message: '测试数据',
        last_success_ms: null, next_retry_ms: 0,
        queue: [{ account: 'ready', source: '登录确认', ts_ms: Date.now(), login_confirmed: true }],
        missing_password_accounts: ['missing', 'still_missing'],
        unconfirmed_password_accounts: ['unconfirmed']
      };
      const lolSnapshot = {
        ...clone(snapshot), config:{...clone(snapshot.config),enabled:false,remote_path:'/backup/lol-accounts.txt'},
        queue:[], missing_password_accounts:[], unconfirmed_password_accounts:[], message:'LOL 账号备份'
      };
      const shared = {state_version:1,
        connection:{host:snapshot.config.host,port:snapshot.config.port,username:snapshot.config.username,password:snapshot.config.password,fingerprint:''},
        games:{steam:{enabled:true,remote_path:snapshot.config.remote_path},lol:{enabled:false,remote_path:lolSnapshot.config.remote_path}},migration_warning:null};
      const emit = (name, payload) => (listeners[name] || []).forEach(fn => fn({ payload: clone(payload) }));
      const publish = () => {
        snapshot.state_version++;
        const event=clone(snapshot); event.config.password='';
        emit('backup-changed',event);
      };
      const lolToolsDefault = {
        client_connected: false,
        client_state: 'disconnected',
        client_error: null,
        blue_essence: null,
        orange_essence: null,
        champions: [
          { id: 157, name: '疾风剑豪 亚索', tags: ['Fighter', 'Assassin'], be_price: 4800, original_price: 4800, owned: false },
          { id: 103, name: '九尾妖狐 阿狸', tags: ['Mage', 'Assassin'], be_price: 6300, original_price: 6300, owned: false },
          { id: 86, name: '德玛西亚之力 盖伦', tags: ['Fighter', 'Tank'], be_price: 450, original_price: 450, owned: false },
          { id: 1, name: '黑暗之女 安妮', tags: ['Mage'], be_price: 450, original_price: 450, owned: true },
          { id: 64, name: 'Lee Sin', tags: ['Fighter', 'Assassin'], be_price: 1350, original_price: 1350, owned: false },
          { id: 777, name: '封魔剑魂 永恩', tags: ['Assassin', 'Fighter'], be_price: 3150, original_price: 3150, owned: false },
          { id: 901, name: '炽炎雏龙 斯莫德', tags: ['Marksman', 'Mage'], be_price: 7800, original_price: 7800, owned: false },
          { id: 412, name: '魂锁典狱长 锤石', tags: ['Support', 'Fighter'], be_price: 4800, original_price: 4800, owned: false }
        ],
        priority_champions: [1, 157, 103],
        fill_cheapest_after_priority: true,
        stop_on_unaffordable_priority: false,
        be_loot_count: 5,
        be_capsule_count: 2,
        be_shard_count: 4,
        be_perm_count: 1,
        be_expected_essence: 1890,
        oe_loot_count: 9,
        oe_skin_shard_count: 4,
        oe_statstone_count: 3,
        oe_other_count: 2,
        oe_expected_essence: 2450,
        oe_expected_essence_no_statstones: 1850,
        running_task: null
      };
      window.backupFixture = { snapshot, lolSnapshot, shared, lolAccounts:[], calls: [], accounts: [], loginResult: null, loginError: null,
        generation: 0, operation: null, status: { paths_valid: {}, steam_running: false, lol_guard_on: false },
        settings: { accent: '#5E8BFF', close_behavior: 'tray', autostart: false, start_minimized: false, global_cover_on: false },
        failSettings: false, failGuard: false, holdSetPaths: false,
        lolTools: clone(lolToolsDefault), lolToolsRunSeq: 100, holdLolTask: false, failLolTask: false, holdLolSnapshot: false,
        holdLogin: false, earlyFinal: null, holdStatus: false, statusResolvers: [],
        failSync: false, failSave: false, clipboardText:null, clipboardSequence:0, emit, publish,
        logs:[], holdLogs:false, logResolvers:[], updateDownloads:0,
        update:{current_version:'0.1.17',latest_version:null,available:false,status:'idle',message:'',downloaded_path:null} };
      Object.defineProperty(navigator,'clipboard',{value:{writeText:async value=>{
        const f=window.backupFixture;f.copied=value;f.clipboardText=value;f.clipboardSequence++;
      }}});
      window.__TAURI__ = {
        event: { listen: async (name, fn) => { (listeners[name] ||= []).push(fn); return () => {}; } },
        dialog: { open: async () => null },
        window: { getCurrentWindow: () => ({ onCloseRequested: async () => {}, minimize() {}, hide() {}, close() {} }) },
        core: { invoke: async (command, args = {}) => {
          window.backupFixture.calls.push({ command, args: clone(args) });
          if(command==='shared_backup_get') return clone(shared);
          if(command==='backup_connection_test'){
            const f=window.backupFixture;
            if(f.holdSharedTest) await new Promise(resolve=>f.releaseSharedTest=resolve);
            if(f.failSharedTest) throw Error('fixture shared connection failure');
            return {fingerprint:'fixture-test-key',message:'公共连接测试通过'};
          }
          if(command==='backup_destination_test'){
            const f=window.backupFixture;
            if(f.holdDestinationTest) await new Promise(resolve=>f.releaseDestinationTest=resolve);
            if(f.failDestinationTest) throw Error('fixture destination test failure');
            return {fingerprint:'fixture-pinned-key',message:'当前备份文件路径测试通过'};
          }
          if(command==='backup_connection_save'||command==='backup_destination_save'){
            const f=window.backupFixture,isConnection=command==='backup_connection_save';
            if(isConnection&&f.holdSharedSave) await new Promise(resolve=>f.releaseSharedSave=resolve);
            if(isConnection&&f.failSharedSave) throw Error('fixture shared save failure');
            if(!isConnection&&f.failDestinationSave) throw Error('fixture destination save failure');
            if(isConnection) shared.connection=clone(args.connection);
            else shared.games[args.game]=clone(args.destination);
            shared.migration_warning=null;shared.state_version++;
            const saved=clone(shared);
            // A newer notification can arrive before the save IPC returns.
            shared.connection.fingerprint='fixture-pinned-key';shared.state_version++;
            snapshot.config={...clone(shared.connection),...clone(shared.games.steam)};
            lolSnapshot.config={...clone(shared.connection),...clone(shared.games.lol)};
            snapshot.state_version++;lolSnapshot.state_version++;
            emit('shared-backup-changed',null);emit('backup-changed',{...clone(snapshot),config:{...clone(snapshot.config),password:''}});
            emit('lol-backup-changed',{...clone(lolSnapshot),config:{...clone(lolSnapshot.config),password:''}});
            return saved;
          }
          if(command === 'backup_get') return clone(snapshot);
          if(command === 'lol_accounts_list') return clone(window.backupFixture.lolAccounts);
          if(command === 'lol_account_fill_wegame') {
            const f=window.backupFixture;
            if(f.holdLolFill) await new Promise(resolve=>f.releaseLolFill=resolve);
            if(f.failLolFill) throw {message:'fixture WeGame password input unavailable'};
            if(f.missingWeGameComponent) return 'driver_required';
            return f.unknownLolFill ? null : 'input_sent';
          }
          if(command === 'wegame_component_status') {
            const f=window.backupFixture;
            if(f.holdComponentCheck) await new Promise(resolve=>f.releaseComponentCheck=resolve);
            if(f.failComponentCheck) throw Error('fixture component busy');
            return f.unknownComponentCheck?null:{state:f.componentRestart?'restart_required':f.missingWeGameComponent?'missing':'ready',license:'MIT License\nCopyright (c) 2021 Travis Nickles'};
          }
          if(command === 'wegame_component_install') {
            const f=window.backupFixture;
            if(f.holdComponentInstall) await new Promise(resolve=>f.releaseComponentInstall=resolve);
            if(f.failComponentInstall) throw Error('已取消 Windows 授权，尚未安装组件');
            if(f.unknownComponentInstall) return null;
            f.missingWeGameComponent=false;
            return f.componentRestart?'restart_required':'ready';
          }
          if(command === 'wegame_component_open_link') return null;
          if(command.startsWith('lol_account_')) {
            const f=window.backupFixture;
            if(f.holdLolAccount) await new Promise(resolve=>f.releaseLolAccount=resolve);
            if(f.failLolAccount) throw new Error('fixture LOL save failure');
            const index=f.lolAccounts.findIndex(a=>a.account_name.toLowerCase()===args.accountName.toLowerCase());
            if(command==='lol_account_save'){
              const a={account_name:args.accountName,password:args.password,favorite:index>=0?f.lolAccounts[index].favorite:false};
              if(index>=0) f.lolAccounts[index]=a; else f.lolAccounts.unshift(a);
              if(!lolSnapshot.queue.some(row=>row.account===a.account_name)) lolSnapshot.queue.push({account:a.account_name});
            }else if(command==='lol_account_favorite'){if(index<0)throw Error('missing');f.lolAccounts[index].favorite=args.favorite;}
            else if(command==='lol_account_delete'){f.lolAccounts.splice(index,1);lolSnapshot.queue=lolSnapshot.queue.filter(a=>a.account!==args.accountName);}
            lolSnapshot.state_version++;emit('lol-accounts-changed',null);return null;
          }
          if(command==='lol_backup_get') return clone(lolSnapshot);
          if(command==='lol_backup_sync'){
            const f=window.backupFixture;
            if(f.holdLolSync) await new Promise(resolve=>f.releaseLolSync=resolve);
            if(f.failLolSync) throw Error('fixture LOL network failure');
            lolSnapshot.queue=args.account?lolSnapshot.queue.filter(a=>a.account!==args.account):[];
            lolSnapshot.state_version++;lolSnapshot.last_success_ms=Date.now();lolSnapshot.message='LOL 备份完成';
            return clone(lolSnapshot);
          }

          if(command === 'get_status') {
            const f = window.backupFixture;
            if(f.holdStatus) return new Promise(resolve => f.statusResolvers.push(resolve));
            return clone({ ...f.status, steam_operation: f.operation });
          }
          if(command === 'get_settings') return clone(window.backupFixture.settings);
          if(command === 'set_settings') {
            const f = window.backupFixture;
            if(f.holdSettings) await new Promise(resolve => f.releaseSettings = resolve);
            if(f.failSettings) throw new Error('fixture settings write error');
            f.settings = clone(args.settings);
            return null;
          }
          if(command === 'start') {
            const f = window.backupFixture;
            if(f.failGuard) throw new Error('fixture guard start error');
            f.status.lol_guard_on = true;
            return null;
          }
          if(command === 'stop') {
            const f = window.backupFixture;
            f.status.lol_guard_on = false;
            return { count: 42, elapsed_ms: 65000 };
          }
          if(command === 'set_paths') {
            const f = window.backupFixture;
            if(f.holdSetPaths) await new Promise(resolve => f.releaseSetPaths = resolve);
            const lolOk = !args.lolRoot || !args.lolRoot.includes('invalid');
            const steamOk = !args.steamRoot || !args.steamRoot.includes('invalid');
            f.status = {
              ...f.status,
              lol_root: args.lolRoot || null,
              steam_root: args.steamRoot || null,
              paths_valid: { lol: lolOk, steam: steamOk }
            };
            return clone({ ...f.status, steam_operation: f.operation });
          }
          if(command === 'lol_tools_get_config') {
            const f = window.backupFixture;
            if(f.holdLolConfig) await new Promise(resolve => f.releaseLolConfig = resolve);
            return {
              priority_champions: clone(f.lolTools.priority_champions || []),
              fill_cheapest_after_priority: f.lolTools.fill_cheapest_after_priority !== false,
              stop_on_unaffordable_priority: !!f.lolTools.stop_on_unaffordable_priority,
              champions_cache: clone((f.lolTools.champions || []).map(c => ({ id: c.id, name: c.name, tags: c.tags || [], be_price: c.be_price })))
            };
          }
          if(command === 'lol_tools_snapshot') {
            const f = window.backupFixture;
            if(f.holdLolSnapshot) await new Promise(resolve => f.releaseLolSnapshot = resolve);
            return clone(f.lolTools);
          }
          if(command === 'lol_tools_save_config') {
            const f = window.backupFixture;
            if(f.holdLolSave) await new Promise(resolve => f.releaseLolSave = resolve);
            f.lolTools.priority_champions = clone(args.priorityChampions || []);
            f.lolTools.fill_cheapest_after_priority = !!args.fillCheapestAfterPriority;
            if(args.stopOnUnaffordablePriority !== undefined) {
              f.lolTools.stop_on_unaffordable_priority = !!args.stopOnUnaffordablePriority;
            }
            return null;
          }
          if(command === 'lol_tools_stop') {
            if(window.backupFixture.failLolStop) throw new Error('stop rpc failed');
            return null;
          }
          if(command === 'lol_tools_buy_champions' || command === 'lol_tools_disenchant_be' || command === 'lol_tools_disenchant_oe') {
            const f = window.backupFixture;
            const runId = ++f.lolToolsRunSeq;
            const task = command.replace('lol_tools_', '');
            if(f.failLolTask) throw new Error('fixture LOL tool transport failure');
            if(f.holdLolTask) {
              f.activeLolRunId = runId;
              await new Promise(resolve => f.releaseLolTask = resolve);
            }
            const finalPayload = {
              task,
              run_id: runId,
              running: false,
              finished: true,
              cancelled: !!f.lolTaskCancelled,
              done: 2,
              total: 2,
              succeeded: f.lolTaskFailed ? 1 : 2,
              failed: f.lolTaskFailed ? 1 : 0,
              skipped: 0,
              essence_delta: command === 'lol_tools_disenchant_oe' ? (args.skipStatstones ? 1850 : 2450) : command === 'lol_tools_disenchant_be' ? 1890 : 0,
              remaining_essence: command === 'lol_tools_buy_champions' ? 200 : null,
              phase: 'done',
              stopping: false,
              current_item: '亚索',
              retry_in_secs: null,
              failure_reasons: f.lolTaskFailed ? ['阿狸：商店暂时繁忙，请稍后重试'] : [],
              message: f.lolTaskFailed ? '完成 1 项，失败 1 项' : '任务执行完成'
            };
            // 先推送事件，再返回相同 run_id 终态结果，严格测试双 Toast / 双刷新去重
            emit('lol-tools-progress', finalPayload);
            return finalPayload;
          }
          if(command === 'accounts_list') {
            if(window.backupFixture.accountsError) throw new Error('fixture Data is temporarily unreadable');
            return clone(window.backupFixture.accounts);
          }
          if(command === 'set_steam_account_favorite') {
            const f=window.backupFixture;
            if(f.holdFavorite) await new Promise(resolve=>f.releaseFavorite=resolve);
            if(f.failFavorite) throw new Error('fixture save failure');
            const account=f.accounts.find(a=>a.account_name.toLowerCase()===args.accountName.toLowerCase());
            if(!account) throw new Error('fixture missing account');
            account.favorite=args.favorite;
            return null;
          }
          if(command === 'clipboard_read') {
            const f=window.backupFixture;
            if(f.clipboardFail) throw new Error('fixture clipboard is locked');
            const result=args.sequence===f.clipboardSequence?null:{sequence:f.clipboardSequence,text:f.clipboardText};
            if(f.holdClipboard) return new Promise(resolve=>f.releaseClipboard=()=>resolve(clone(result)));
            return clone(result);
          }
          if(command === 'account_password') {
            if(window.backupFixture.passwordMissing) throw {message:'本机未保存该账号的可用密码，请先补充密码'};
            return ' visible ---- password ';
          }
          if(command === 'delete_account') {
            await new Promise(resolve=>setTimeout(resolve,40));
            const f=window.backupFixture;
            f.accounts=f.accounts.filter(account=>args.accountName
              ?account.account_name.toLowerCase()!==args.accountName.toLowerCase():account.steam_id64!==args.sid64);
            return args.accountName || 'fixture_delete';
          }
          if(command === 'list_logs') {
            const f=window.backupFixture, logs=clone(f.logs.filter(l=>args.filter==='all'||l.kind===args.filter));
            if(f.holdLogs) return new Promise(resolve=>f.logResolvers.push(()=>resolve(logs)));
            return logs;
          }
          if(command === 'clear_logs') {
            const f=window.backupFixture;
            if(f.failClear) throw new Error('模拟日志文件不可写');
            const old=f.logs.length;
            f.logs=f.logs.filter(l=>args.filter!=='all'&&l.kind!==args.filter);
            emit('logs-cleared',{filter:args.filter});
            return old-f.logs.length;
          }
          if(command === 'update_status') return clone(window.backupFixture.update);
          if(command === 'check_update') {
            const f=window.backupFixture;
            f.update={...f.update,status:'checking',message:'正在检查更新'};emit('update-changed',f.update);
            await new Promise(resolve=>setTimeout(resolve,40));
            f.update={...f.update,...(f.updateCheckResult||{status:'idle',available:false,message:'当前已是最新版本'})};
            emit('update-changed',f.update);return clone(f.update);
          }
          if(command === 'download_update') {
            const f=window.backupFixture;f.updateDownloads++;
            f.update={...f.update,status:'downloading',message:'正在下载更新'};emit('update-changed',f.update);
            if(f.holdDownload) await new Promise(resolve=>f.releaseDownload=resolve);
            else await new Promise(resolve=>setTimeout(resolve,40));
            f.update={...f.update,status:f.failDownload?'error':'downloaded',
              message:f.failDownload?'模拟下载失败':'已下载，请退出程序后替换原 EXE，保留 Data',
              downloaded_path:f.failDownload?null:'D:\\GameReady\\Data\\updates\\GameReady-0.1.17-windows-x64.exe'};
            emit('update-changed',f.update);return clone(f.update);
          }
          if(command === 'switch_account' || command === 'login_new') {
            const f = window.backupFixture, generation = ++f.generation;
            const operation = (phase,message) => {
              f.operation = { generation, phase, message, sid64: args.sid64 || null, account_name: args.accountName || args.account || null };
              emit('steam-operation',f.operation);
            };
            operation('starting','正在启动 Steam');
            if(f.holdLogin) await new Promise(resolve => f.releaseLogin = resolve);
            else await new Promise(resolve => setTimeout(resolve, 40));
            if(f.loginError){ operation('idle',''); throw { message: f.loginError }; }
            const result = { pending:false, ...clone(f.loginResult), generation };
            operation(result.pending ? 'waiting' : 'idle',result.pending ? result.message : '');
            if(f.earlyFinal) emit('steam-login-finished',{ name:'Saved Player', pending:false, generation, ...f.earlyFinal });
            return result;
          }
          if(command === 'steam_cover') {
            const f = window.backupFixture, generation = ++f.generation;
            f.operation = {generation,phase:'applying',message:'正在写入配置',sid64:f.status.current_steam_id64};
            emit('steam-operation',f.operation);
            await new Promise(resolve => f.releaseCover = resolve);
            f.operation = {...f.operation,phase:'idle',message:''}; emit('steam-operation',f.operation);
            return {ok:3,total:3,failed:[],auto_restarted:true};
          }
          if(command === 'backup_save_password') {
            await new Promise(resolve => setTimeout(resolve, 40));
            if(window.backupFixture.failSave) throw { message: '模拟本地保存失败' };
            snapshot.missing_password_accounts = snapshot.missing_password_accounts.filter(a => a !== args.account);
            snapshot.unconfirmed_password_accounts.push(args.account);
            snapshot.message = args.account + '：密码已补充，可点击同步';
            publish(); emit('steam-accounts-changed', null);
            return clone(snapshot);
          }
          if(command === 'backup_sync') {
            snapshot.status = 'syncing'; publish();
            await new Promise(resolve => setTimeout(resolve, 80));
            if(window.backupFixture.failSync) {
              snapshot.status = 'network_error'; snapshot.message = '模拟网络中断，记录保留'; publish();
              throw { message: snapshot.message };
            }
            snapshot.queue = snapshot.queue.filter(a => args.account && a.account !== args.account);
            snapshot.unconfirmed_password_accounts = snapshot.unconfirmed_password_accounts.filter(a => args.account && a !== args.account);
            snapshot.status = 'idle'; snapshot.last_success_ms = Date.now();
            snapshot.message = args.account ? args.account + '：同步成功' : '同步成功：已同步 2 个账号；1 个账号待补充密码';
            publish();
            return clone(snapshot);
          }
          throw new Error('Unexpected IPC: ' + command);
        } }
      };
    });
    await page.goto(pathToFileURL(path.resolve(__dirname, '../assets/index.html')).href + '#steam');
    // App startup intentionally selects the first game tab instead of the URL hash.
    await page.locator('#nav-steam').click();
    await page.waitForFunction(()=>document.querySelector('#page-steam').classList.contains('show'));
    assert.equal(await page.locator('#doLogin').evaluate(button=>button.previousElementSibling.id),'recognizeLogin');
    const parseCases=[
      ['player---Pass!1','player','Pass!1'],['steam_user----------p_a---ss','steam_user','p_a---ss'],
      ['player@@@@P@ss','player','P@ss'],['player____Pass!1','player','Pass!1'],['player💥💥p:word','player','p:word'],
      ['player    pass with spaces','player','pass with spaces'],['player\tPass!1','player','Pass!1'],
      ['player - Pass!1','player','Pass!1'],['player|Pass!1','player','Pass!1'],['player：Pass!1','player','Pass!1'],
      ['player|P@@ss','player','P@@ss'],['player p@@ss','player','p@@ss'],
      ['账号: {player} 密码: {P@ss---!}','player','P@ss---!'],['Steam账号：player，密码：P@ss!','player','P@ss!'],
      ['Account = player; Password = " a b "','player',' a b '],['密码: P@ss! 账号: player','player','P@ss!'],
      ['用户名 player 密码 Pass!1','player','Pass!1'],['user@example.test====P@ss!','user@example.test','P@ss!'],
      ['账号:1234567890密码:fixture:secret','1234567890','fixture:secret'],
      ['1234567890密码:fixture:secret','1234567890','fixture:secret'],
      ['“账号：1234567890密码：fixture:密码:secret”','1234567890','fixture:密码:secret'],
      ['"1234567890密码:fixture:secret"','1234567890','fixture:secret'],
      ['‘1234567890密碼：fixture:secret’','1234567890','fixture:secret'],
      ['accountpassword:fixture:secret','accountpassword','fixture:secret'],
      ['{"account":"player","password":" p : 123 "}','player',' p : 123 '],['player---Pass!1\r\n','player','Pass!1']
    ];
    for(const [text,account,password] of parseCases){
      assert.deepEqual(await page.evaluate(value=>parseLoginClipboard(value),text),{account,password});
    }
    for(const text of [null,'','ordinarytext','只有一段说明','player--','player---','player@@@@','---secret','player\npassword',
      'https://example.test/page','"https://example.test/page"','C:\\folder\\file','user____name----pass',
      '密码:fixture-secret','1234567890密码:','说明文本密码:fixture-secret']){
      assert.equal(await page.evaluate(value=>parseLoginClipboard(value),text),null);
    }
    assert.deepEqual(await page.evaluate(()=>parseLoginClipboard('user____name----pass',['user____name'])),
      {account:'user____name',password:'pass'});
    assert.equal(await page.locator('#recognizeLogin').isHidden(),true);
    async function fixtureClipboard(text,fail=false){
      await page.evaluate(async ({text,fail})=>{
        const f=window.backupFixture;f.clipboardText=text;f.clipboardSequence++;f.clipboardFail=fail;
        await refreshLoginClipboard(true);
      },{text,fail});
    }
    await fixtureClipboard('player----first-password');
    await page.locator('#recognizeLogin').waitFor({state:'visible'});
    assert.equal(await page.locator('#page-steam .add-row').evaluate(row=>row.scrollWidth<=row.clientWidth),true);
    assert.equal(await page.locator('#recognizeLogin').isEnabled(),true);
    await page.locator('#recognizeLogin').click();
    await page.waitForFunction(()=>document.querySelector('#fUser').value==='player');
    assert.equal(await page.locator('#fPass').inputValue(),'first-password');
    assert.equal(await page.locator('#fPass').getAttribute('type'),'text');
    await page.evaluate(()=>{const f=window.backupFixture;f.clipboardText='changed:::latest-password';f.clipboardSequence++;});
    await page.locator('#recognizeLogin').click();
    await page.waitForFunction(()=>document.querySelector('#fUser').value==='changed');
    assert.equal(await page.locator('#fPass').inputValue(),'latest-password');
    await page.evaluate(()=>{const f=window.backupFixture;f.clipboardText='';f.clipboardSequence++;});
    await page.locator('#recognizeLogin').click();
    await page.waitForFunction(()=>document.querySelector('#recognizeLogin').hidden);
    assert.equal(await page.locator('#fPass').inputValue(),'latest-password','A stale recognized clipboard cannot overwrite the draft');
    await fixtureClipboard('player---old');
    await page.evaluate(()=>{const f=window.backupFixture;f.holdClipboard=true;f.clipboardSequence++;refreshLoginClipboard();});
    await page.waitForFunction(()=>typeof window.backupFixture.releaseClipboard==='function');
    await page.locator('#recognizeLogin').click();
    await page.evaluate(()=>{
      const f=window.backupFixture;f.clipboardText='new_player---new-password';f.clipboardSequence++;f.holdClipboard=false;f.releaseClipboard();
    });
    await page.waitForFunction(()=>document.querySelector('#fUser').value==='new_player');
    assert.equal(await page.locator('#fPass').inputValue(),'new-password','An older in-flight read cannot win over click-time clipboard data');
    await fixtureClipboard('player---password',true);
    assert.equal(await page.locator('#recognizeLogin').isHidden(),true);
    await fixtureClipboard('player---password');
    assert.equal(await page.locator('#recognizeLogin').isEnabled(),true);
    await page.screenshot({path:path.resolve(__dirname,'../target/login-recognition-ui.png')});
    assert.equal(await page.evaluate(()=>window.backupFixture.calls.some(c=>['login_new','switch_account','backup_sync','backup_save_password'].includes(c.command))),false);
    await fixtureClipboard(null);
    await page.locator('#fUser').fill('');await page.locator('#fPass').fill('');
    console.log('PASS clipboard formats, button order/state, plaintext fill-only behavior and stale-read protection');
    await page.locator('#openBackup').click();
    const card = account => page.locator(`.backup-account[data-account="${account}"]`);
    async function assertFeedbackVisible(tone) {
      const feedback = page.locator('#backupFeedback');
      assert.equal(await feedback.getAttribute('data-tone'), tone);
      assert.equal(await feedback.evaluate(node => {
        const rect = node.getBoundingClientRect();
        const dialog = node.closest('.backup-modal').getBoundingClientRect();
        const hit = document.elementFromPoint(rect.left + rect.width / 2, rect.top + rect.height / 2);
        return rect.top >= dialog.top && rect.bottom <= dialog.bottom && (hit === node || node.contains(hit));
      }), true, 'Result must be visible inside the dialog, not clipped or covered');
    }
    assert.equal(await page.locator('#backupQueueCount').textContent(), '4');
    assert.equal(await card('unconfirmed').locator('.backup-state').textContent(), '待验证');
    assert.equal(await card('unconfirmed').locator('button').textContent(), '同步');
    assert.equal(await card('missing').locator('button').textContent(), '补充密码');
    assert.equal(await page.getByRole('button', { name: '验证登录', exact: true }).count(), 0);
    assert.equal(await page.locator('#backupSync').textContent(), '全部同步');

    await card('missing').getByRole('button', { name: '补充密码' }).click();
    await page.locator('#backupAccountPassword').fill(' saved ---- password ');
    await page.evaluate(() => window.backupFixture.publish());
    assert.equal(await page.locator('#backupAccountPassword').inputValue(), ' saved ---- password ');
    assert.equal(await page.locator('#backupAccountPassword').evaluate(el => document.activeElement === el), true);
    await page.screenshot({ path: path.resolve(__dirname, '../target/backup-password-ui.png') });
    await card('missing').getByRole('button', { name: '确认', exact: true }).click();
    await page.waitForFunction(() => !document.querySelector('#backupAccountPassword'));
    assert.equal(await card('missing').locator('button').textContent(), '同步');
    assert.equal(await card('missing').locator('.backup-state').textContent(), '待验证');
    const passwordCalls = await page.evaluate(() => window.backupFixture.calls.filter(c => c.command === 'backup_save_password'));
    assert.deepEqual(passwordCalls[0].args, { account: 'missing', password: ' saved ---- password ' });
    assert.equal(await page.evaluate(() => window.backupFixture.calls.some(c => ['login_new','switch_account','backup_sync'].includes(c.command))), false);
    console.log('PASS password-only save, state labels, live button update, draft/focus preservation');

    await card('missing').getByRole('button', { name: '同步', exact: true }).click();
    await page.waitForFunction(() => !document.querySelector('.backup-account[data-account="missing"]'));
    assert.equal(await card('unconfirmed').count(), 1);
    assert.equal(await page.locator('#backupQueueCount').textContent(), '3');
    assert.match(await page.locator('#backupFeedback').textContent(), /missing：同步成功/);
    assert.deepEqual(await page.evaluate(() => window.backupFixture.calls.filter(c => c.command === 'backup_sync').at(-1).args), { account: 'missing' });
    // A slow stale response must not reinsert an already synchronized account.
    await page.evaluate(() => {
      const f = window.backupFixture, old = structuredClone(f.snapshot);
      old.state_version--; old.unconfirmed_password_accounts.push('missing');
      f.emit('backup-changed', old);
    });
    assert.equal(await card('missing').count(), 0);
    await page.evaluate(() => {
      const f = window.backupFixture;
      f.snapshot.missing_password_accounts.push(...Array.from({ length: 12 }, (_, i) => 'history_' + i));
      f.snapshot.message = '后台正在同步其他账号';
      f.publish();
      document.querySelector('#backupMask .modal-body').scrollTop = 0;
    });
    assert.match(await page.locator('#backupFeedback').textContent(), /missing：同步成功/);
    await assertFeedbackVisible('success');
    await page.screenshot({ path: path.resolve(__dirname, '../target/backup-single-success-ui.png') });
    await page.evaluate(() => {
      const f = window.backupFixture;
      f.snapshot.missing_password_accounts = f.snapshot.missing_password_accounts.filter(a => !a.startsWith('history_'));
      f.publish();
    });
    console.log('PASS scoped single-account sync, result feedback, removal, stale event rejection');

    await page.evaluate(() => window.backupFixture.failSync = true);
    await card('unconfirmed').getByRole('button', { name: '同步', exact: true }).click();
    await page.waitForFunction(() => document.querySelector('#backupFeedback').textContent.includes('模拟网络中断'));
    assert.equal(await card('unconfirmed').locator('button').isEnabled(), true);
    assert.equal(await page.locator('#backupQueueCount').textContent(), '3');
    await assertFeedbackVisible('error');
    await page.evaluate(() => window.backupFixture.failSync = false);
    await page.locator('#backupSync').click();
    await page.waitForFunction(() => document.querySelector('#backupQueueCount').textContent === '1');
    assert.equal(await card('still_missing').count(), 1);
    assert.equal(await page.locator('#backupSync').isDisabled(), true);
    assert.deepEqual(await page.evaluate(() => window.backupFixture.calls.filter(c => c.command === 'backup_sync').at(-1).args), { account: null });
    assert.match(await page.locator('#backupFeedback').textContent(), /同步成功/);
    await assertFeedbackVisible('success');
    await page.screenshot({ path: path.resolve(__dirname, '../target/backup-all-success-ui.png') });
    console.log('PASS failed sync retention/retry, all-unsynced request, missing-password retention');

    await card('still_missing').getByRole('button', { name: '补充密码' }).click();
    await page.locator('#backupAccountPassword').fill('retry-password');
    await page.evaluate(() => window.backupFixture.failSave = true);
    await page.locator('#backupAccountPassword').press('Enter');
    await page.waitForFunction(() => document.querySelector('#backupFeedback').textContent.includes('模拟本地保存失败'));
    assert.equal(await page.locator('#backupAccountPassword').inputValue(), 'retry-password');
    assert.equal(await card('still_missing').getByRole('button', { name: '确认', exact: true }).isEnabled(), true);
    await card('still_missing').getByRole('button', { name: '取消', exact: true }).click();
    assert.equal(await page.locator('#backupAccountPassword').count(), 0);
    assert.equal(await page.evaluate(() => backupPasswordDraft), '');
    console.log('PASS save error feedback, retry input retention, cancel clears password');

    await page.evaluate(() => {
      const f=window.backupFixture;
      backupSnapshot=null; backupResult=null;
      f.snapshot.status='idle'; f.snapshot.last_success_ms=Date.now(); f.snapshot.message='fixture previous upload';
      toast('fixture baseline'); f.publish();
    });
    assert.equal(await page.locator('#tkTxt').textContent(),'fixture baseline','Initial snapshots must not announce historical success');
    await page.evaluate(() => {
      const f=window.backupFixture;
      setBackupFeedback('旧手动成功结果','success',true);
      f.snapshot.status='syncing'; f.publish();
      f.snapshot.status='idle'; f.snapshot.last_success_ms+=1; f.snapshot.message='fixture completed'; f.publish();
    });
    assert.equal(await page.locator('#tkTxt').textContent(),'NAS 自动备份完成：fixture completed');
    assert.equal(await page.locator('#backupFeedback').textContent(),'NAS 自动备份完成：fixture completed');
    await assertFeedbackVisible('success');
    await page.evaluate(() => {
      const f=window.backupFixture; toast('fixture keep newer activity');
      f.emit('backup-changed',f.snapshot);
      const stale=structuredClone(f.snapshot);stale.state_version--;stale.last_success_ms+=100;stale.message='stale success';
      f.emit('backup-changed',stale);
      f.snapshot.message='fixture inventory refresh';f.publish();
    });
    assert.equal(await page.locator('#tkTxt').textContent(),'fixture keep newer activity','Duplicate, stale, and unrelated snapshots must stay silent');
    assert.equal(await page.locator('#backupFeedback').textContent(),'NAS 自动备份完成：fixture completed');
    await page.evaluate(() => {
      const f=window.backupFixture;
      f.snapshot.status='syncing';f.publish();
      f.snapshot.status='network_error';f.snapshot.message='fixture connection failed';
      f.snapshot.next_retry_ms=Date.now()+60000;f.publish();
    });
    assert.match(await page.locator('#tkTxt').textContent(),/^NAS 自动同步失败：fixture connection failed/);
    assert.match(await page.locator('#backupFeedback').textContent(),/^NAS 自动同步失败：fixture connection failed/);
    assert.equal(await page.locator('#backupIndicator').getAttribute('data-state'),'warning');
    await assertFeedbackVisible('error');
    await page.evaluate(() => {
      const f=window.backupFixture;toast('fixture duplicate error must stay silent');
      f.emit('backup-changed',f.snapshot);f.publish();
    });
    assert.equal(await page.locator('#tkTxt').textContent(),'fixture duplicate error must stay silent');
    await page.evaluate(() => {
      const f=window.backupFixture;
      f.snapshot.status='auth_error'; f.snapshot.next_retry_ms=0; f.snapshot.message='fixture authentication failed'; f.publish();
      toast('fixture password-only operation');
      f.snapshot.message='fixture password saved'; f.publish();
    });
    assert.equal(await page.locator('#tkTxt').textContent(),'fixture password-only operation','Changing a password during an existing error is not a new sync failure');
    await page.evaluate(() => {
      const f=window.backupFixture;progStart(()=>'fixture login still running');
      f.snapshot.status='idle';f.snapshot.last_success_ms+=1;f.snapshot.next_retry_ms=0;
      f.snapshot.message='fixture recovered';f.publish();
    });
    assert.equal(await page.locator('#tkTxt').textContent(),'NAS 自动备份完成：fixture recovered');
    assert.equal(await page.evaluate(() => progTimer !== null),true,'NAS notifications cannot stop an active Steam operation');
    await page.evaluate(() => progStop());
    console.log('PASS automatic NAS outcomes are visible, replace stale pinned results, and ignore duplicate/startup snapshots');

    await page.locator('#backupOpenSettings').click();
    await page.waitForFunction(()=>document.querySelector('#page-settings').classList.contains('show'));
    await page.waitForFunction(()=>document.querySelector('#sharedBackupHost').value==='nas.example.test');
    assert.equal(await page.locator('#backupMask').isVisible(),false,'Queue closes before the common settings dialog opens');
    assert.equal(await page.locator('#backupHost,#lolBackupHost,#backupConfigTab,#lolBackupConfigTab').count(),0,'There is only one editable SFTP connection');
    assert.equal(await page.locator('#sharedBackupMask [role="switch"],#sharedBackupSteamPath,#sharedBackupLolPath').count(),0,'Common settings contain no game destinations');
    const destinationsBefore=await page.evaluate(()=>structuredClone(window.backupFixture.shared.games));
    await page.evaluate(()=>{const f=window.backupFixture;f.shared.migration_warning='旧连接不一致，请确认公共连接后保存';f.shared.state_version++;f.emit('shared-backup-changed',null);});
    await page.waitForFunction(()=>!document.querySelector('#sharedBackupMigration').hidden);
    await page.locator('#sharedBackupHost').fill('updated.example.test');
    assert.equal(await page.evaluate(()=>sharedBackupDirty),true);
    await page.evaluate(()=>window.backupFixture.emit('shared-backup-changed',null));
    await page.waitForFunction(()=>document.querySelector('#sharedBackupHost').value==='updated.example.test');
    const savesBefore=await page.evaluate(()=>window.backupFixture.calls.filter(c=>c.command==='backup_connection_save').length);
    await page.locator('#sharedBackupPort').fill('0');await page.locator('#sharedBackupSave').click();
    assert.match(await page.locator('#sharedBackupFeedback').textContent(),/端口/);
    await page.locator('#sharedBackupPort').fill('2022');
    assert.equal(await page.evaluate(()=>window.backupFixture.calls.filter(c=>c.command==='backup_connection_save').length),savesBefore);
    await page.evaluate(()=>{window.backupFixture.holdSharedTest=true;});
    await page.locator('#sharedBackupTest').click();
    await page.waitForFunction(()=>typeof window.backupFixture.releaseSharedTest==='function');
    assert.equal(await page.locator('#sharedBackupSave').isDisabled(),true);
    assert.equal(await page.locator('#sharedBackupPassword').isDisabled(),true);
    await page.evaluate(()=>sharedBackupAction('test'));
    assert.equal(await page.evaluate(()=>window.backupFixture.calls.filter(c=>c.command==='backup_connection_test').length),1);
    await page.evaluate(()=>{const f=window.backupFixture;f.holdSharedTest=false;f.releaseSharedTest();});
    await page.waitForFunction(()=>document.querySelector('#sharedBackupTestLight').dataset.state==='passed');
    await page.locator('#sharedBackupUser').fill('fixture-updated');
    assert.equal(await page.locator('#sharedBackupTestLight').getAttribute('data-state'),'untested','Changing connection credentials invalidates the connection test');
    await page.evaluate(()=>{window.backupFixture.failSharedTest=true;});await page.locator('#sharedBackupTest').click();
    await page.waitForFunction(()=>document.querySelector('#sharedBackupTestLight').dataset.state==='failed');
    await page.evaluate(()=>{window.backupFixture.failSharedTest=false;window.backupFixture.failSharedSave=true;});
    await page.locator('#sharedBackupSave').click();
    await page.waitForFunction(()=>document.querySelector('#sharedBackupFeedback').textContent.includes('fixture shared save failure'));
    assert.equal(await page.evaluate(()=>sharedBackupDirty),true,'Failed saves preserve the common draft');
    await page.evaluate(()=>{window.backupFixture.failSharedSave=false;});await page.locator('#sharedBackupSave').click();
    await page.waitForFunction(()=>!sharedBackupBusy);
    assert.equal(await page.evaluate(()=>sharedBackupDirty),false);
    assert.equal(await page.locator('#sharedBackupHost').inputValue(),'updated.example.test');
    assert.equal(await page.locator('#sharedBackupPassword').inputValue(),'fixture-nas-password','Notifications fetch full settings and cannot erase the stored connection password');
    assert.equal(await page.evaluate(()=>sharedBackupFingerprint),'fixture-pinned-key','Newer common configuration wins over a stale save response');
    assert.equal(await page.locator('#sharedBackupMigration').isHidden(),true);
    await page.evaluate(()=>{const stale=structuredClone(window.backupFixture.shared);stale.state_version--;stale.connection.host='stale.example.test';applySharedBackup(stale,true);});
    assert.equal(await page.locator('#sharedBackupHost').inputValue(),'updated.example.test');
    assert.deepEqual(await page.evaluate(()=>window.backupFixture.snapshot.config.host),'updated.example.test');
    assert.deepEqual(await page.evaluate(()=>window.backupFixture.lolSnapshot.config.host),'updated.example.test');
    await page.locator('#sharedBackupMask .modal-body').evaluate(n=>n.scrollTop=0);
    await page.screenshot({path:path.resolve(__dirname,'../target/shared-backup-settings-ui.png'),animations:'disabled'});
    assert.deepEqual(await page.evaluate(()=>window.backupFixture.shared.games),destinationsBefore,'Saving common connection leaves both game settings unchanged');
    await page.locator('#closeBackupSettings').click();
    await page.screenshot({path:path.resolve(__dirname,'../target/backup-settings-entry-ui.png'),animations:'disabled'});
    await page.locator('#nav-steam').click();await page.locator('#openBackup').click();
    await page.waitForFunction(()=>document.querySelector('#backupPath').value==='/backup/accounts.txt');
    assert.equal(await page.locator('#backupMask #backupEnabled').count(),1);
    assert.equal(await page.locator('#backupMask #lolBackupPath,#backupMask #sharedBackupHost').count(),0);
    const connectionBefore=await page.evaluate(()=>structuredClone(window.backupFixture.shared.connection));
    const lolBefore=await page.evaluate(()=>structuredClone(window.backupFixture.shared.games.lol));
    await page.locator('#backupPath').fill('/backup/lol-accounts.txt');await page.locator('#backupTargetSave').click();
    assert.match(await page.locator('#backupTargetFeedback').textContent(),/不同的备份文件/);
    await page.locator('#backupPath').fill('relative.txt');await page.locator('#backupTargetSave').click();
    assert.match(await page.locator('#backupTargetFeedback').textContent(),/绝对路径/);
    await page.locator('#backupPath').fill('/backup/steam-draft.txt');
    const syncBefore=await page.evaluate(()=>window.backupFixture.calls.filter(c=>c.command==='backup_sync').length);
    await page.evaluate(()=>backupAction('sync'));
    assert.match(await page.locator('#backupFeedback').textContent(),/请先保存/);
    assert.equal(await page.evaluate(()=>window.backupFixture.calls.filter(c=>c.command==='backup_sync').length),syncBefore);
    await page.evaluate(()=>{const f=window.backupFixture;f.emit('shared-backup-changed',null);});
    assert.equal(await page.locator('#backupPath').inputValue(),'/backup/steam-draft.txt');
    await page.evaluate(()=>{window.backupFixture.holdDestinationTest=true;});
    await page.locator('#backupTargetTest').click();
    await page.waitForFunction(()=>typeof window.backupFixture.releaseDestinationTest==='function');
    assert.equal(await page.locator('#backupTargetSave').isDisabled(),true);
    await page.evaluate(()=>destinationAction('steam','test'));
    assert.equal(await page.evaluate(()=>window.backupFixture.calls.filter(c=>c.command==='backup_destination_test').length),1);
    await page.evaluate(()=>{const f=window.backupFixture;f.holdDestinationTest=false;f.releaseDestinationTest();});
    await page.waitForFunction(()=>document.querySelector('#backupTargetTestLight').dataset.state==='passed');
    await page.evaluate(()=>{const f=window.backupFixture;f.shared.connection.host='changed.example.test';f.shared.state_version++;f.emit('shared-backup-changed',null);});
    await page.waitForFunction(()=>document.querySelector('#backupTargetTestLight').dataset.state==='untested');
    assert.equal(await page.locator('#backupPath').inputValue(),'/backup/steam-draft.txt','Connection updates preserve the game draft but clear its old test');
    await page.evaluate(connection=>{const f=window.backupFixture;f.shared.connection=connection;f.shared.state_version++;f.emit('shared-backup-changed',null);},connectionBefore);
    await page.evaluate(()=>{const f=window.backupFixture;f.holdDestinationTest=true;f.releaseDestinationTest=null;});
    await page.locator('#backupTargetTest').click();
    await page.waitForFunction(()=>typeof window.backupFixture.releaseDestinationTest==='function');
    await page.evaluate(()=>{const f=window.backupFixture;f.shared.connection.host='late-change.example.test';f.shared.state_version++;f.emit('shared-backup-changed',null);});
    await page.waitForFunction(()=>sharedBackupSnapshot.connection.host==='late-change.example.test');
    await page.evaluate(()=>{const f=window.backupFixture;f.holdDestinationTest=false;f.releaseDestinationTest();});
    await page.waitForFunction(()=>!destinationForms.steam.busy);
    assert.equal(await page.locator('#backupTargetTestLight').getAttribute('data-state'),'untested','A late result cannot validate a different saved connection');
    await page.evaluate(connection=>{const f=window.backupFixture;f.shared.connection=connection;f.shared.state_version++;f.emit('shared-backup-changed',null);},connectionBefore);
    await page.evaluate(()=>{window.backupFixture.failDestinationTest=true;});await page.locator('#backupTargetTest').click();
    await page.waitForFunction(()=>document.querySelector('#backupTargetTestLight').dataset.state==='failed');
    await page.evaluate(()=>{window.backupFixture.failDestinationTest=false;window.backupFixture.failDestinationSave=true;});
    await page.locator('#backupTargetSave').click();
    await page.waitForFunction(()=>document.querySelector('#backupTargetFeedback').textContent.includes('fixture destination save failure'));
    assert.equal(await page.evaluate(()=>destinationForms.steam.dirty),true);
    await page.locator('#backupPath').fill('/backup/accounts.txt');
    await page.evaluate(()=>{
      window.backupFixture.failDestinationSave=false;
      document.querySelector('#sharedBackupHost').value='unsaved-connection.example.test';markSharedBackupDirty();
      const path=document.querySelector('#lolBackupPath');path.value='/backup/unsaved-lol.txt';path.dispatchEvent(new Event('input'));
    });
    await page.locator('#backupTargetSave').click();
    await page.waitForFunction(()=>!destinationForms.steam.busy&&!destinationForms.steam.dirty);
    assert.deepEqual(await page.evaluate(()=>window.backupFixture.shared.connection),connectionBefore,'Game save never commits the common draft');
    assert.deepEqual(await page.evaluate(()=>window.backupFixture.shared.games.lol),lolBefore,'Steam save never commits the LOL draft');
    assert.equal(await page.locator('#sharedBackupHost').inputValue(),'unsaved-connection.example.test');
    assert.equal(await page.locator('#lolBackupPath').inputValue(),'/backup/unsaved-lol.txt');
    await page.evaluate(()=>{sharedBackupDirty=false;destinationForms.lol.dirty=false;applySharedBackup(window.backupFixture.shared,true);});
    await page.locator('#backupMask .modal-body').evaluate(n=>n.scrollTop=0);
    await page.screenshot({path:path.resolve(__dirname,'../target/steam-backup-settings-ui.png'),animations:'disabled'});
    console.log('PASS scoped backup settings: common connection only, independent game destinations, scoped IPC, test/save failures, draft isolation, stale responses and connection invalidation');

    await page.screenshot({ path: path.resolve(__dirname, '../target/backup-sync-ui.png'),animations:'disabled' });
    await page.locator('#closeBackup').click();
    await page.evaluate(() => {
      const f = window.backupFixture;
      f.accounts = [{ steam_id64: '76561198000000001', account_name: 'saved_player',
        persona_name: 'Saved Player', timestamp: 1728000000 }];
      f.loginResult = { name: 'Saved Player', message: '已登录 Saved Player，配置覆盖完成', ok: true };
      f.emit('steam-accounts-changed', null);
    });
    await page.evaluate(async () => {
      const f=window.backupFixture, saved=f.accounts[0];
      f.accounts=[{...saved,steam_id64:'76561198000000002',account_name:'middle',timestamp:1728000001},saved,
        {...saved,steam_id64:'76561198000000003',account_name:'newest',timestamp:1728000002000},
        {...saved,steam_id64:'76561198000000004',account_name:'unknown',timestamp:0}];
      f.status={...f.status,steam_running:true,current_steam_id64:saved.steam_id64};
      await refreshAccounts();await refreshStatus();
    });
    await page.waitForFunction(()=>!acctBusy);
    assert.deepEqual(await page.locator('#acctCards .acct').evaluateAll(rows=>rows.map(row=>row.dataset.sid)),
      ['76561198000000003','76561198000000002','76561198000000001','76561198000000004']);
    assert.equal(await page.locator('#acctCards .acct').nth(2).evaluate(row=>row.classList.contains('cur')),true,
      'An older current account must not be pinned above a more recent login');
    for(const target of ['body','#fPass']) {
      assert.equal(await page.locator(target).evaluate(node=>node.dispatchEvent(new MouseEvent('contextmenu',
        {bubbles:true,cancelable:true,button:2}))),false);
      assert.equal(await page.locator('#accountMenu').isHidden(),true);
    }
    const copiedCard=page.locator('#acctCards .acct[data-sid="76561198000000001"]');
    await copiedCard.dispatchEvent('contextmenu',{clientX:475,clientY:650,button:2});
    assert.equal(await page.locator('#accountMenu').isVisible(),true);
    assert.deepEqual(await page.locator('#accountMenu button').allTextContents(),['复制账号','复制密码']);
    assert.equal(await page.locator('#accountMenu').evaluate(menu=>{
      const r=menu.getBoundingClientRect();return r.left>=0&&r.top>=0&&r.right<=innerWidth&&r.bottom<=innerHeight;
    }),true);
    await page.evaluate(()=>renderAccountsPage());
    assert.equal(await page.locator('#accountMenu').isVisible(),true,'A status redraw must keep the menu open');
    await page.screenshot({path:path.resolve(__dirname,'../target/account-context-menu-ui.png')});
    await page.getByRole('menuitem',{name:'复制账号',exact:true}).click();
    await page.waitForFunction(()=>window.backupFixture.copied==='saved_player');
    assert.equal(await page.locator('#accountMenu').isHidden(),true);
    await copiedCard.click({button:'right'});
    await page.getByRole('menuitem',{name:'复制密码',exact:true}).click();
    await page.waitForFunction(()=>window.backupFixture.copied===' visible ---- password ');
    assert.deepEqual(await page.evaluate(()=>window.backupFixture.calls.filter(c=>c.command==='account_password').at(-1).args),
      {sid64:'76561198000000001',accountName:'saved_player'});
    assert.equal(await page.locator('#tkTxt').textContent(),'密码已复制');
    await page.evaluate(()=>window.backupFixture.passwordMissing=true);
    await copiedCard.click({button:'right'});
    await page.getByRole('menuitem',{name:'复制密码',exact:true}).click();
    await page.waitForFunction(()=>document.querySelector('#tkTxt').textContent.includes('请先补充密码'));
    assert.equal(await page.evaluate(()=>window.backupFixture.copied),' visible ---- password ');
    await copiedCard.click({button:'right'});
    await page.keyboard.press('ArrowDown');await page.keyboard.press('Escape');
    assert.equal(await page.locator('#accountMenu').isHidden(),true);
    assert.equal(await copiedCard.evaluate(row=>document.activeElement===row),true);
    await copiedCard.click({button:'right'});await page.locator('#fUser').click();
    assert.equal(await page.locator('#accountMenu').isHidden(),true);
    await page.evaluate(async()=>{
      const f=window.backupFixture;f.passwordMissing=false;f.accounts=f.accounts.filter(a=>a.account_name==='saved_player');
      f.status={...f.status,steam_running:false,current_steam_id64:null};await refreshAccounts();await refreshStatus();
    });
    console.log('PASS recent-login ordering, global native context-menu suppression, scoped copy menus and clipboard results');
    const savedLogin = page.locator('#acctCards .acct').getByRole('button', { name: '登录', exact: true });
    const savedRow = page.locator('#acctCards .acct[data-sid="76561198000000001"]');
    async function clickSavedLogin(){ await savedRow.hover(); await savedLogin.click(); }
    await page.mouse.move(0,0);
    await page.locator('#fUser').focus();
    assert.equal(await savedLogin.evaluate(node=>getComputedStyle(node.parentElement).opacity),'0');
    await savedRow.hover();
    await page.waitForFunction(()=>getComputedStyle(document.querySelector('#acctCards .acct .op')).opacity==='1');
    assert.equal(await savedLogin.isVisible(),true);
    await page.mouse.move(0,0);
    await savedRow.focus();
    await page.waitForFunction(()=>getComputedStyle(document.querySelector('#acctCards .acct .op')).opacity==='1');
    await page.screenshot({path:path.resolve(__dirname,'../target/account-hover-actions-ui.png')});
    console.log('PASS account actions hide at rest, slide into view on hover and remain keyboard accessible');
    async function assertLoginFeedback(message, ok) {
      await page.waitForFunction(text => document.querySelector('#tkTxt').textContent === text, message);
      assert.equal(await page.locator('#ticker').getAttribute('class'), 'ticker' + (ok == null ? '' : ok ? ' ok' : ' err'));
      assert.equal(await page.evaluate(() => progTimer), null, 'Completion must stop progress messages');
    }
    await clickSavedLogin();
    await assertLoginFeedback('已登录 Saved Player，配置覆盖完成', true);
    assert.deepEqual(await page.evaluate(() => window.backupFixture.calls.find(c => c.command === 'switch_account').args),
      { sid64: '76561198000000001', accountName:'saved_player' });
    await page.evaluate(() => window.backupFixture.loginResult = {
      name: 'Saved Player', message: '已登录 Saved Player，但配置覆盖失败：模拟写入失败', ok: false
    });
    await clickSavedLogin();
    await assertLoginFeedback('已登录 Saved Player，但配置覆盖失败：模拟写入失败', false);
    console.log('PASS account-list login displays configuration success/failure and stops progress');

    await page.evaluate(() => window.backupFixture.loginResult = {
      name: 'new_player', message: '已登录 new_player，配置覆盖完成', ok: true
    });
    await page.locator('#fUser').fill(' new_player ');
    await page.locator('#fPass').fill(' visible password ');
    await page.locator('#doLogin').click();
    await assertLoginFeedback('已登录 new_player，配置覆盖完成', true);
    assert.deepEqual(await page.evaluate(() => window.backupFixture.calls.find(c => c.command === 'login_new').args),
      { account: 'new_player', password: ' visible password ' });
    assert.equal(await page.locator('#fPass').inputValue(), '');
    assert.equal(await page.locator('#doLogin').isEnabled(), true);
    await page.evaluate(() => window.backupFixture.loginResult = {
      name: 'new_player', message: '已登录 new_player，但配置覆盖失败：模拟注册表写入失败', ok: false
    });
    await page.locator('#fUser').fill('new_player');
    await page.locator('#fPass').fill('visible password');
    await page.locator('#doLogin').click();
    await assertLoginFeedback('已登录 new_player，但配置覆盖失败：模拟注册表写入失败', false);
    assert.equal(await page.locator('#fPass').inputValue(), 'visible password', 'An unsuccessful result retains credentials for retry');
    console.log('PASS new-account login preserves password input and displays configuration outcomes');

    await page.evaluate(() => window.backupFixture.loginError = 'Steam 启动失败');
    await clickSavedLogin();
    await assertLoginFeedback('Steam 启动失败', false);
    await page.evaluate(() => {
      const f=window.backupFixture; f.loginError=null;
      f.loginResult={name:'Saved Player',message:'请在 Steam 完成验证，随后自动应用配置',ok:true,pending:true};
    });
    await clickSavedLogin();
    await assertLoginFeedback('请在 Steam 完成验证，随后自动应用配置', null);
    assert.equal(await page.evaluate(() => toastTimer),null,'Waiting feedback has no fade-out timer');
    await page.evaluate(async () => {
      const f=window.backupFixture;
      f.status={...f.status,steam_running:true,current_steam_id64:f.accounts[0].steam_id64};
      await refreshStatus();
    });
    assert.equal(await page.locator('#acctCards .acct.cur').count(),0,'Waiting target is not a confirmed current account');
    const pendingLogin = savedRow.getByRole('button',{name:'登录中…',exact:true});
    await savedRow.hover();
    assert.equal(await pendingLogin.isDisabled(),true,'The same account stays disabled throughout verification');
    const pendingCalls = await page.evaluate(()=>window.backupFixture.calls.filter(c=>c.command==='switch_account').length);
    await page.evaluate(()=>{
      document.querySelector('#acctCards .acct .go').click();
      doSwitch(window.backupFixture.accounts[0]);
    });
    assert.equal(await page.evaluate(()=>window.backupFixture.calls.filter(c=>c.command==='switch_account').length),pendingCalls,
      'Neither clicks nor direct repeat calls can restart the pending account');
    for(const ok of [true, false]) {
      const message = ok ? '后台已确认登录，配置覆盖完成' : '后台已确认登录，但配置覆盖失败：模拟文件占用';
      await page.evaluate(({ message, ok }) => {
        const f=window.backupFixture;
        f.status={...f.status,steam_running:false,current_steam_id64:null};
        f.operation={generation:++f.generation,phase:'applying',message:'正在应用配置',sid64:f.accounts[0].steam_id64};
        f.emit('steam-operation',f.operation);
        f.emit('steam-login-finished', { name: 'Saved Player', message, ok, generation:f.generation,pending:false });
      }, { message, ok });
      await assertLoginFeedback(message, ok);
      assert.equal(await savedLogin.isEnabled(),true,'Final success or failure restores the login action');
    }
    assert.equal(await page.evaluate(() => window.backupFixture.calls.some(c => c.command === 'steam_cover')), false,
      'Login configuration is applied once by the backend, never by a second frontend IPC');
    console.log('PASS pending verification feedback, truthful current-account badge, late outcomes, no duplicate cover IPC');
    for(const action of ['switch', 'new']) {
      const progress = await page.evaluate(action => {
        const f = window.backupFixture;
        f.loginError = null;
        f.loginResult = { name: 'current_player', message: '本次登录配置覆盖完成', ok: true };
        if(action === 'switch') doSwitch(f.accounts[0]);
        else {
          document.querySelector('#fUser').value = 'current_player';
          document.querySelector('#fPass').value = 'visible password';
          document.querySelector('#doLogin').click();
        }
        const message = document.querySelector('#tkTxt').textContent, timer = progTimer;
        f.emit('steam-login-finished', { name: 'old_player', message: '上次后台登录失败', ok: false,generation:f.generation-1,pending:false });
        f.emit('steam-operation',{generation:f.generation-1,phase:'idle',message:'旧操作',sid64:null});
        return { busy: switchBusy || loginBusy, messageUnchanged: document.querySelector('#tkTxt').textContent === message,
          timerUnchanged: timer !== null && progTimer === timer };
      }, action);
      assert.deepEqual(progress, { busy: true, messageUnchanged: true, timerUnchanged: true },
        'A previous late event must not replace active ' + action + ' login progress');
      await assertLoginFeedback('本次登录配置覆盖完成', true);
    }
    console.log('PASS late login events preserve active switch/new login progress and IPC results');
    await page.evaluate(() => {
      const f=window.backupFixture;
      f.loginResult={name:'Saved Player',message:'迟到的等待结果',ok:true,pending:true};
      f.earlyFinal={message:'最终确认已先到达',ok:true};
    });
    await clickSavedLogin();
    await assertLoginFeedback('最终确认已先到达',true);
    await page.evaluate(() => {
      const f=window.backupFixture; f.earlyFinal=null;
      f.emit('steam-operation',{generation:f.generation,phase:'waiting',message:'迟到的等待阶段',sid64:f.accounts[0].steam_id64});
    });
    await assertLoginFeedback('最终确认已先到达',true);
    console.log('PASS final-before-pending result and late same-generation phase rejection');

    await page.evaluate(() => {
      const f=window.backupFixture; f.holdLogin=true;
      f.loginResult={name:'submitted_player',message:'提交的账号已完成',ok:true};
    });
    await page.locator('#fUser').fill('submitted_player');
    await page.locator('#fPass').fill('submitted password');
    await page.locator('#doLogin').click();
    await page.waitForFunction(() => typeof window.backupFixture.releaseLogin === 'function');
    await page.locator('#fUser').fill('next_player');
    await page.locator('#fPass').fill('next password');
    await page.evaluate(() => {const f=window.backupFixture;f.holdLogin=false;f.releaseLogin();});
    await assertLoginFeedback('提交的账号已完成',true);
    assert.equal(await page.locator('#fUser').inputValue(),'next_player');
    assert.equal(await page.locator('#fPass').inputValue(),'next password');
    console.log('PASS edits to next-login draft survive the previous result');

    for(const phase of ['stopping','applying','starting','restoring']) {
      const count = await page.evaluate(phase => {
        const f=window.backupFixture;
        f.operation={generation:++f.generation,phase,message:'阶段 '+phase,sid64:f.accounts[0].steam_id64};
        f.emit('steam-operation',f.operation);
        return f.calls.length;
      },phase);
      assert.equal(await page.locator('#doLogin').isDisabled(),true);
      assert.equal(await page.locator('#coverBtn').isDisabled(),true);
      assert.equal(await savedRow.getByRole('button',{name:'登录中…',exact:true}).isDisabled(),true,
        'The target account indicates login progress in every backend phase');
      assert.equal(await page.locator('#acctCards .acct button:enabled').count(),0);
      await page.evaluate(() => {doSwitch(window.backupFixture.accounts[0]);document.querySelector('#doLogin').click();document.querySelector('#coverBtn').click();});
      assert.equal(await page.evaluate(() => window.backupFixture.calls.length),count);
    }
    await page.evaluate(() => {
      const f=window.backupFixture;
      f.operation={...f.operation,phase:'idle',message:''};f.emit('steam-operation',f.operation);
    });
    assert.equal(await savedLogin.isEnabled(),true);
    assert.equal(await page.locator('#doLogin').isEnabled(),true);
    console.log('PASS every busy backend phase locks controls and idle unlocks them');

    const current = await page.evaluate(async () => {
      const f=window.backupFixture; f.holdStatus=true;
      const first=refreshStatus(), second=refreshStatus();
      f.statusResolvers[1]({...f.status,current_steam_id64:'newer'});await second;
      f.statusResolvers[0]({...f.status,current_steam_id64:'older'});await first;
      f.holdStatus=false;
      return state.currentSid64;
    });
    assert.equal(current,'newer');
    const phaseAfterStaleStatus = await page.evaluate(async () => {
      const f=window.backupFixture; f.holdStatus=true; f.statusResolvers=[];
      const oldOperation=structuredClone(f.operation), request=refreshStatus();
      f.operation={generation:++f.generation,phase:'applying',message:'最新覆盖阶段',sid64:f.accounts[0].steam_id64};
      f.emit('steam-operation',f.operation);
      f.statusResolvers[0]({...f.status,steam_operation:oldOperation});await request;
      f.holdStatus=false;
      const phase=steamOperation.phase;
      f.operation={...f.operation,phase:'idle',message:''};f.emit('steam-operation',f.operation);
      return phase;
    });
    assert.equal(phaseAfterStaleStatus,'applying');
    console.log('PASS stale status responses cannot roll back current-account state');

    await page.evaluate(() => {
      const f=window.backupFixture;
      f.operation={generation:++f.generation,phase:'waiting',message:'旧路径等待登录',sid64:f.accounts[0].steam_id64};
      f.emit('steam-operation',f.operation);
      f.operation={generation:++f.generation,phase:'idle',message:'Steam 路径已更新，上次登录确认已取消',sid64:null};
      applyStatus({...f.status,steam_operation:f.operation});
    });
    await assertLoginFeedback('Steam 路径已更新，上次登录确认已取消',null);
    assert.equal(await page.locator('#doLogin').isEnabled(),true);
    await page.evaluate(() => {
      const f=window.backupFixture;
      f.emit('steam-login-finished',{generation:f.generation-1,pending:false,ok:true,name:'old_player',message:'旧路径错误成功'});
      f.operation={...f.operation,message:''};f.emit('steam-operation',f.operation);
    });
    await assertLoginFeedback('Steam 路径已更新，上次登录确认已取消',null);
    console.log('PASS path-change cancellation replaces waiting feedback and empty idle stays silent');

    await page.evaluate(() => {
      const f=window.backupFixture;
      f.accounts.push({ steam_id64:'76561198000000002',account_name:'fresh_player',persona_name:'Fresh Player',timestamp:1728000001 });
      f.status={...f.status,steam_running:true,current_steam_id64:'76561198000000002'};
      applyStatus({...f.status,steam_operation:f.operation});
    });
    await page.waitForFunction(() => [...document.querySelectorAll('#acctCards .acct')].some(card=>card.textContent.includes('fresh_player')));
    assert.match(await page.locator('#acctCards .acct.cur').textContent(),/fresh_player/);
    console.log('PASS active SteamID change refreshes new account without waiting for a history event');
    await page.evaluate(async () => {
      const f=window.backupFixture;f.accounts=f.accounts.filter(a=>a.account_name!=='fresh_player');
      f.status={...f.status,steam_running:true,current_steam_id64:f.accounts[0].steam_id64};
      await refreshStatus();
    });
    await page.locator('#coverBtn').click();
    await page.waitForFunction(() => typeof window.backupFixture.releaseCover === 'function');
    await page.waitForTimeout(1300);
    assert.equal(await page.locator('#coverBadge').textContent(),'进行中');
    assert.notEqual(await page.locator('#coverBtn').evaluate(el=>el.style.getPropertyValue('--p')),'100');
    await page.evaluate(() => window.backupFixture.releaseCover());
    await page.waitForFunction(() => document.querySelector('#coverBadge').textContent === '完成');
    assert.equal(await page.locator('#coverBtn').evaluate(el=>el.style.getPropertyValue('--p')),'100');
    console.log('PASS cover shows real completion rather than reaching 100% on a timer');
    const sessionBeforeDeletion=await page.evaluate(async()=>{
      const f=window.backupFixture;
      f.accounts.push({steam_id64:'76561198000000009',account_name:'fixture_delete',persona_name:'Delete Fixture',timestamp:1728000000});
      await refreshAccounts();
      return {sid:state.currentSid64,generation:steamGeneration,loginCalls:f.calls.filter(c=>['switch_account','login_new'].includes(c.command)).length};
    });
    const deletedCard=page.locator('#acctCards .acct[data-sid="76561198000000009"]');
    await deletedCard.hover();
    await deletedCard.getByRole('button',{name:'删除',exact:true}).click();
    await page.waitForFunction(()=>window.backupFixture.calls.some(c=>c.command==='delete_account'));
    assert.equal(await page.locator('.modal-mask.show').count(),0,'Delete must execute without a confirmation dialog');
    await page.waitForFunction(()=>!document.querySelector('#acctCards .acct[data-sid="76561198000000009"]'));
    assert.deepEqual(await page.evaluate(()=>window.backupFixture.calls.filter(c=>c.command==='delete_account').map(c=>c.args)),
      [{sid64:'76561198000000009',accountName:'fixture_delete'}]);
    assert.match(await page.locator('#tkTxt').textContent(),/已删除 fixture_delete/);
    assert.deepEqual(await page.evaluate(()=>({sid:state.currentSid64,generation:steamGeneration,
      loginCalls:window.backupFixture.calls.filter(c=>['switch_account','login_new'].includes(c.command)).length})),sessionBeforeDeletion);
    assert.equal(await page.locator('#acctCards .acct.cur').getAttribute('data-sid'),sessionBeforeDeletion.sid);
    console.log('PASS deleting another account preserves the current session and never starts a login request');

    await page.evaluate(async()=>{
      const f=window.backupFixture;
      f.accounts.push({steam_id64:'76561198000000009',account_name:'fixture_delete',persona_name:'Delete Fixture',timestamp:1728000000});
      f.operation={generation:++f.generation,phase:'waiting',message:'等待登录确认',sid64:f.accounts[0].steam_id64,account_name:f.accounts[0].account_name};
      f.emit('steam-operation',f.operation);
      await refreshAccounts();
    });
    const pendingBeforeDeletion=await page.evaluate(()=>structuredClone(steamOperation));
    await deletedCard.hover();
    await deletedCard.getByRole('button',{name:'删除',exact:true}).click();
    await page.waitForFunction(()=>!delBusy && !document.querySelector('#acctCards .acct[data-account="fixture_delete"]'));
    assert.deepEqual(await page.evaluate(()=>steamOperation),pendingBeforeDeletion);
    assert.equal(await page.locator('#acctCards .acct[data-account="'+pendingBeforeDeletion.account_name.toLowerCase()+'"]').getByRole('button',{name:'登录中…',exact:true}).isDisabled(),true);
    await page.evaluate(()=>{
      const f=window.backupFixture;f.operation={...f.operation,phase:'idle',message:''};f.emit('steam-operation',f.operation);
    });
    console.log('PASS deleting another account also preserves a pending login confirmation');

    await page.evaluate(async()=>{
      const f=window.backupFixture;
      f.accounts=[{steam_id64:'',account_name:'portable_one',persona_name:'',timestamp:0},
        {steam_id64:'',account_name:'portable_two',persona_name:'',timestamp:0}];
      f.status={...f.status,steam_running:false,current_steam_id64:null,paths_valid:{}};
      f.operation=null;steamOperation=null;
      await refreshStatus();await refreshAccounts();
    });
    await page.waitForFunction(()=>document.querySelectorAll('#acctCards .acct').length===2 && !acctBusy);
    const portableOne=page.locator('#acctCards .acct[data-account="portable_one"]');
    const portableTwo=page.locator('#acctCards .acct[data-account="portable_two"]');
    assert.equal(await portableOne.locator('.acct-name > span').first().textContent(),'portable_one');
    assert.equal(await portableTwo.locator('.acct-name > span').first().textContent(),'portable_two');
    assert.equal(await portableOne.locator('.acct-favorite').getAttribute('aria-pressed'),'false');
    await portableOne.getByRole('button',{name:'收藏 portable_one'}).click();
    await page.waitForFunction(()=>document.querySelector('#acctCards .acct[data-account="portable_one"] .acct-favorite')?.getAttribute('aria-pressed')==='true');
    assert.deepEqual(await page.evaluate(()=>window.backupFixture.calls.filter(c=>c.command==='set_steam_account_favorite').at(-1).args),
      {accountName:'portable_one',favorite:true});
    assert.equal(await portableTwo.locator('.acct-favorite').getAttribute('aria-pressed'),'false');
    await page.evaluate(async()=>await refreshAccounts());
    assert.equal(await portableOne.locator('.acct-favorite').getAttribute('aria-pressed'),'true','Favorite survives a fresh account read');
    await portableOne.getByRole('button',{name:'取消收藏 portable_one'}).click();
    await page.waitForFunction(()=>document.querySelector('#acctCards .acct[data-account="portable_one"] .acct-favorite')?.getAttribute('aria-pressed')==='false');
    await page.evaluate(()=>{window.backupFixture.holdFavorite=true;});
    await portableOne.getByRole('button',{name:'收藏 portable_one'}).click();
    await page.waitForFunction(()=>typeof window.backupFixture.releaseFavorite==='function');
    assert.equal(await portableOne.locator('.acct-favorite').isDisabled(),true,'Repeated clicks are blocked while the write is pending');
    await page.evaluate(async()=>await refreshAccounts());
    assert.equal(await portableOne.locator('.acct-favorite').getAttribute('aria-pressed'),'false','An old read does not pretend the write succeeded');
    await page.evaluate(()=>{const f=window.backupFixture;f.holdFavorite=false;f.releaseFavorite();});
    await page.waitForFunction(()=>document.querySelector('#acctCards .acct[data-account="portable_one"] .acct-favorite')?.getAttribute('aria-pressed')==='true');
    await portableOne.getByRole('button',{name:'取消收藏 portable_one'}).click();
    await page.waitForFunction(()=>document.querySelector('#acctCards .acct[data-account="portable_one"] .acct-favorite')?.getAttribute('aria-pressed')==='false');
    await page.evaluate(()=>{window.backupFixture.failFavorite=true;});
    await portableOne.getByRole('button',{name:'收藏 portable_one'}).click();
    await page.waitForFunction(()=>document.querySelector('#tkTxt').textContent.includes('收藏更新失败'));
    assert.equal(await portableOne.locator('.acct-favorite').getAttribute('aria-pressed'),'false','A failed write must not appear saved');
    await page.evaluate(()=>{window.backupFixture.failFavorite=false;});
    console.log('PASS account favorite toggles, persists across reads, and reports write failures');
    await portableTwo.click({button:'right'});
    await page.getByRole('menuitem',{name:'复制账号',exact:true}).click();
    await page.waitForFunction(()=>window.backupFixture.copied==='portable_two');
    await portableTwo.click({button:'right'});
    await page.getByRole('menuitem',{name:'复制密码',exact:true}).click();
    assert.deepEqual(await page.evaluate(()=>window.backupFixture.calls.filter(c=>c.command==='account_password').at(-1).args),
      {sid64:'',accountName:'portable_two'});
    await portableTwo.click({button:'right'});
    await page.evaluate(()=>{
      const f=window.backupFixture;
      f.stableRow=document.querySelector('#acctCards .acct[data-account="portable_two"]');
      f.pollCount=f.calls.filter(c=>c.command==='accounts_list').length;
    });
    await page.waitForFunction(()=>window.backupFixture.calls.filter(c=>c.command==='accounts_list').length>window.backupFixture.pollCount);
    assert.equal(await page.locator('#accountMenu').isVisible(),true,'An unchanged periodic read preserves the open menu');
    assert.equal(await page.evaluate(()=>window.backupFixture.stableRow===document.querySelector('#acctCards .acct[data-account="portable_two"]')),true);
    await page.keyboard.press('Escape');
    assert.equal(await portableTwo.evaluate(row=>document.activeElement===row),true);
    await page.evaluate(()=>{
      const f=window.backupFixture;
      f.loginResult={name:'portable_one',message:'等待 portable_one 验证',pending:true,ok:false};
    });
    await portableOne.hover();await portableOne.getByRole('button',{name:'登录',exact:true}).click();
    await page.waitForFunction(()=>steamOperation?.phase==='waiting');
    assert.equal(await portableOne.getByRole('button',{name:'登录中…'}).isDisabled(),true);
    assert.equal(await portableTwo.getByRole('button',{name:'登录',exact:true}).isEnabled(),true,
      'Unknown SteamIDs must not mark every portable account as the pending login target');
    assert.deepEqual(await page.evaluate(()=>window.backupFixture.calls.filter(c=>c.command==='switch_account').at(-1).args),
      {sid64:'',accountName:'portable_one'});
    await portableTwo.hover();await portableTwo.getByRole('button',{name:'删除',exact:true}).click();
    await page.waitForFunction(()=>!document.querySelector('#acctCards .acct[data-account="portable_two"]'));
    assert.equal(await portableOne.count(),1,'Deleting one account without a SteamID must retain the other');
    assert.deepEqual(await page.evaluate(()=>window.backupFixture.calls.filter(c=>c.command==='delete_account').at(-1).args),
      {sid64:'',accountName:'portable_two'});
    await page.evaluate(()=>{
      const f=window.backupFixture;f.operation=null;steamOperation=null;
      f.accounts.push({steam_id64:'',account_name:'portable_polled',persona_name:'',timestamp:0});
    });
    await page.waitForFunction(()=>!!document.querySelector('#acctCards .acct[data-account="portable_polled"]'));
    await page.evaluate(()=>{
      const f=window.backupFixture;
      f.accounts.push({steam_id64:'',account_name:'portable_focus',persona_name:'',timestamp:0});
      window.dispatchEvent(new Event('focus'));
    });
    await page.waitForFunction(()=>!!document.querySelector('#acctCards .acct[data-account="portable_focus"]'));
    await page.locator('#nav-lol').click();
    await page.evaluate(()=>window.backupFixture.accounts.push({steam_id64:'',account_name:'portable_tab',persona_name:'',timestamp:0}));
    await page.locator('#nav-steam').click();
    await page.waitForFunction(()=>!!document.querySelector('#acctCards .acct[data-account="portable_tab"]'));
    await page.evaluate(async()=>{
      const f=window.backupFixture;f.accountsError=true;f.readErrorToasts=0;
      const originalToast=toast;
      toast=(message,...rest)=>{if(message.includes('账号列表读取失败')) f.readErrorToasts++;return originalToast(message,...rest);};
      try{await refreshAccounts(true);await refreshAccounts(true);}
      finally{toast=originalToast;f.accountsError=false;}
    });
    assert.equal(await page.evaluate(()=>window.backupFixture.readErrorToasts),1);
    assert.equal(await page.locator('#acctCards .acct').count(),4,'A temporary read error must preserve the last loaded rows');
    await page.evaluate(async()=>{window.backupFixture.accounts=[];await refreshAccounts();});
    console.log('PASS portable accounts without SteamIDs: display, scoped copy/login/delete, stable polling, focus/tab refresh and deduplicated read errors');

    const dialogs=[];
    page.on('dialog',async dialog=>{dialogs.push(dialog.message());await dialog.dismiss();});
    await page.evaluate(()=>{
      const f=window.backupFixture;
      f.logs=['lol','steam','acct','lol'].map((kind,index)=>({kind,ts_ms:Date.now()-index*1000,title:kind+' fixture '+index,detail:'',ok:true}));
      state.logsDirty=true;
    });
    await page.locator('#nav-logs').click();
    await page.waitForFunction(()=>document.querySelectorAll('#list .entry').length===4);
    await page.locator('#chips [data-f="lol"]').click();
    await page.waitForFunction(()=>document.querySelectorAll('#list .entry').length===2);
    await page.locator('#clearLogs').click();
    await page.waitForFunction(()=>document.querySelectorAll('#list .entry').length===0);
    assert.deepEqual(await page.evaluate(()=>window.backupFixture.logs.map(l=>l.kind)),['steam','acct']);
    for(const kind of ['steam','acct']) {
      await page.locator(`#chips [data-f="${kind}"]`).click();
      await page.waitForFunction(()=>document.querySelectorAll('#list .entry').length===1);
      await page.locator('#clearLogs').click();
      await page.waitForFunction(()=>document.querySelectorAll('#list .entry').length===0);
    }
    assert.deepEqual(await page.evaluate(()=>window.backupFixture.calls.filter(c=>c.command==='clear_logs').map(c=>c.args.filter)),['lol','steam','acct']);
    await page.evaluate(()=>{
      const f=window.backupFixture;
      f.logs=['lol','steam','acct'].map(kind=>({kind,ts_ms:Date.now(),title:kind+' remaining',detail:'',ok:true}));
    });
    await page.locator('#chips [data-f="all"]').click();
    await page.waitForFunction(()=>document.querySelectorAll('#list .entry').length===3);
    await page.evaluate(()=>{window.backupFixture.holdLogs=true;loadLogs();});
    await page.waitForFunction(()=>window.backupFixture.logResolvers.length===1);
    await page.evaluate(()=>window.backupFixture.holdLogs=false);
    await page.locator('#clearLogs').click();
    await page.waitForFunction(()=>document.querySelectorAll('#list .entry').length===0);
    await page.evaluate(()=>window.backupFixture.logResolvers.shift()());
    await page.waitForTimeout(50);
    assert.equal(await page.locator('#list .entry').count(),0,'An old list response cannot resurrect cleared records');
    assert.deepEqual(await page.evaluate(()=>window.backupFixture.logs),[]);
    assert.equal(await page.evaluate(()=>window.backupFixture.calls.filter(c=>c.command==='clear_logs').at(-1).args.filter),'all');
    assert.deepEqual(dialogs,[],'Log cleanup must execute without confirmation');

    await page.evaluate(()=>{
      const f=window.backupFixture;
      f.logs=[{kind:'lol',ts_ms:Date.now(),title:'new after clear',detail:'',ok:true}];
      f.emit('log-appended',f.logs[0]);
    });
    await page.waitForFunction(()=>document.querySelectorAll('#list .entry').length===1);
    await page.evaluate(()=>window.backupFixture.failClear=true);
    await page.locator('#clearLogs').click();
    await page.waitForFunction(()=>document.querySelector('#tkTxt').textContent.includes('日志清理失败'));
    assert.equal(await page.locator('#list .entry').count(),1);
    await page.evaluate(()=>window.backupFixture.failClear=false);
    await page.screenshot({path:path.resolve(__dirname,'../target/log-clear-ui.png')});
    console.log('PASS log cleanup respects each displayed category, all clears all, no confirmation, stale-read protection and truthful failures');

    await page.evaluate(()=>location.hash='about');
    await page.waitForFunction(()=>document.querySelector('#page-about').classList.contains('show'));
    assert.equal(await page.locator('#titleUpdateBadge').isHidden(),true);
    await page.locator('#upBtn').click();
    await page.waitForFunction(()=>document.querySelector('#upBtnLabel').textContent==='检查更新');
    assert.match(await page.locator('#updateStatus').textContent(),/当前已是最新版本/);
    await page.evaluate(()=>{
      const f=window.backupFixture;
      f.updateCheckResult={available:true,latest_version:'0.1.17',status:'available',message:'发现新版本'};
    });
    await page.locator('#upBtn').click();
    await page.waitForFunction(()=>!document.querySelector('#titleUpdateBadge').hidden);
    assert.match(await page.locator('#titleUpdateBadge').textContent(),/v0\.1\.17/);
    assert.match(await page.locator('#aboutUpdateBadge').textContent(),/v0\.1\.17/);
    assert.equal(await page.locator('.titlebar').evaluate(node=>node.scrollWidth<=node.clientWidth),true);
    await page.locator('#nav-steam').click();
    assert.equal(await page.locator('#titleUpdateBadge').isVisible(),true,'Update hint survives tab navigation');
    await page.evaluate(()=>{const f=window.backupFixture;f.failDownload=true;});
    await page.locator('#titleUpdateBadge').click();
    await page.waitForFunction(()=>document.querySelector('#updateStatus').dataset.state==='error');
    assert.equal(await page.locator('#titleUpdateBadge').isVisible(),true,'Download error retains discovered version');
    assert.equal(await page.locator('#titleUpdateBadge').isEnabled(),true);
    await page.evaluate(()=>{const f=window.backupFixture;f.failDownload=false;f.holdDownload=true;});
    await page.locator('#titleUpdateBadge').click();
    await page.waitForFunction(()=>typeof window.backupFixture.releaseDownload==='function');
    assert.equal(await page.locator('#titleUpdateBadge').isDisabled(),true);
    assert.equal(await page.locator('#upBtn').isDisabled(),true);
    await page.evaluate(()=>{const f=window.backupFixture;f.holdDownload=false;f.releaseDownload();});
    await page.waitForFunction(()=>document.querySelector('#updateStatus').dataset.state==='downloaded');
    assert.equal(await page.locator('#titleUpdateBadge').isVisible(),true);
    assert.match(await page.locator('#updateStatus').textContent(),/Data\\updates/);
    assert.equal(await page.evaluate(()=>window.backupFixture.updateDownloads),2);
    await page.evaluate(()=>location.hash='about');
    await page.waitForFunction(()=>document.querySelector('#page-about').classList.contains('show'));
    await page.waitForFunction(()=>getComputedStyle(document.querySelector('#page-about')).opacity==='1');
    await page.screenshot({path:path.resolve(__dirname,'../target/update-available-ui.png')});
    console.log('PASS current/latest comparison UI, persistent version badges, explicit download, busy state, failure retry and saved-file feedback');
    await page.evaluate(()=>{
      const f=window.backupFixture;
      f.update={...f.update,message:'EXE 已下载；打开所在文件夹失败：模拟资源管理器不可用'};
      f.emit('update-changed',f.update);
    });
    assert.match(await page.locator('#updateStatus').textContent(),/打开所在文件夹失败/);
    assert.match(await page.locator('#updateStatus').textContent(),/Data\\updates/);
    // LOL credentials are visible, selectable text; edits and backups stay separate from Steam.
    await page.evaluate(()=>location.hash='lol');
    await page.waitForFunction(()=>document.querySelector('#page-lol').classList.contains('show'));
    assert.equal(await page.locator('#page-lol .cover-toggle').count(),0);
    assert.equal(await page.locator('#lolBtn').evaluate(n=>n.getBoundingClientRect().width),116);
    async function fixtureLolClipboard(text,fail=false){
      await page.evaluate(async ({text,fail})=>{
        const f=window.backupFixture;f.clipboardText=text;f.clipboardSequence++;f.clipboardFail=fail;
        await refreshLolLoginClipboard(true);
      },{text,fail});
    }
    const lolSaveCount=await page.evaluate(()=>window.backupFixture.calls.filter(c=>c.command==='lol_account_save').length);
    assert.equal(await page.locator('#lolSaveAccount').evaluate(n=>n.previousElementSibling.id),'recognizeLolAccount');
    await fixtureLolClipboard('123456----Visible password!');
    await page.locator('#recognizeLolAccount').waitFor({state:'visible'});
    assert.equal(await page.locator('#lolAccountForm').evaluate(n=>n.scrollWidth<=n.clientWidth),true);
    await page.locator('#recognizeLolAccount').click();
    await page.waitForFunction(()=>document.querySelector('#lolUser').value==='123456');
    assert.equal(await page.locator('#lolPass').inputValue(),'Visible password!');
    assert.equal(await page.locator('#lolPass').getAttribute('type'),'text');
    for(const text of ['"账号:1234567890密码:fixture:secret"','“1234567890密码：fixture:secret”']){
      await fixtureLolClipboard(text);
      await page.locator('#recognizeLolAccount').click();
      await page.waitForFunction(()=>document.querySelector('#lolUser').value==='1234567890');
      assert.equal(await page.locator('#lolPass').inputValue(),'fixture:secret','Password-label recognition preserves the complete password');
    }
    await page.evaluate(()=>{const f=window.backupFixture;f.clipboardText='654321:::new password';f.clipboardSequence++;});
    await page.locator('#recognizeLolAccount').click();
    await page.waitForFunction(()=>document.querySelector('#lolUser').value==='654321');
    assert.equal(await page.locator('#lolPass').inputValue(),'new password','LOL click rereads the current clipboard');
    await page.evaluate(()=>{const f=window.backupFixture;f.clipboardText='not_credentials';f.clipboardSequence++;});
    await page.locator('#recognizeLolAccount').click();
    await page.waitForFunction(()=>document.querySelector('#recognizeLolAccount').hidden);
    assert.equal(await page.locator('#lolPass').inputValue(),'new password','Invalid clipboard does not erase a LOL draft');
    await fixtureLolClipboard('123456----clipboard draft');
    await page.evaluate(()=>{delete window.backupFixture.releaseClipboard;window.backupFixture.holdClipboard=true;});
    await page.locator('#recognizeLolAccount').click();
    await page.waitForFunction(()=>typeof window.backupFixture.releaseClipboard==='function');
    assert.equal(await page.locator('#recognizeLolAccount').isDisabled(),true);
    await page.locator('#lolPass').fill('manual draft');
    await page.evaluate(()=>{const f=window.backupFixture;f.holdClipboard=false;f.releaseClipboard();delete f.releaseClipboard;});
    await page.waitForFunction(()=>!document.querySelector('#recognizeLolAccount').disabled);
    assert.equal(await page.locator('#lolPass').inputValue(),'manual draft','A delayed read cannot overwrite manual typing');
    await page.evaluate(()=>window.backupFixture.holdClipboard=true);
    await page.locator('#recognizeLolAccount').click();
    await page.waitForFunction(()=>typeof window.backupFixture.releaseClipboard==='function');
    await page.evaluate(()=>{const f=window.backupFixture;f.holdClipboard=false;location.hash='steam';});
    await page.waitForFunction(()=>document.querySelector('#page-steam').classList.contains('show'));
    await page.evaluate(()=>{window.backupFixture.releaseClipboard();delete window.backupFixture.releaseClipboard;});
    await page.waitForFunction(()=>!lolRecognizeBusy);
    assert.equal(await page.locator('#lolPass').inputValue(),'manual draft','Navigating away cancels the pending LOL fill');
    await page.evaluate(()=>location.hash='lol');
    await page.waitForFunction(()=>document.querySelector('#page-lol').classList.contains('show'));
    await fixtureLolClipboard('123456----password',true);
    assert.equal(await page.locator('#recognizeLolAccount').isHidden(),true);
    await fixtureLolClipboard('123456----password');
    assert.equal(await page.evaluate(()=>window.backupFixture.calls.filter(c=>c.command==='lol_account_save').length),lolSaveCount,'Recognition never saves or starts backup');
    await page.screenshot({path:path.resolve(__dirname,'../target/lol-recognition-ui.png'),animations:'disabled'});
    console.log('PASS LOL clipboard recognition: numeric accounts, fill-only, latest-read, errors, manual drafts and tab isolation');
    await page.locator('#lolUser').fill('lol_fixture');await page.locator('#lolPass').fill('Visible<&>password');
    await page.locator('#lolSaveAccount').click();
    await page.waitForFunction(()=>document.querySelectorAll('#lolCards .lol-account').length===1);
    const lolCard=page.locator('#lolCards .lol-account').first();
    assert.match(await lolCard.textContent(),/lol_fixture/);assert.match(await lolCard.textContent(),/Visible<&>password/);
    assert.equal(await lolCard.locator('.acct-info').evaluate(n=>getComputedStyle(n).userSelect),'text');
    assert.equal(await lolCard.locator('.value').last().evaluate(n=>n.children.length),0,'Passwords remain plain text, never HTML');
    await lolCard.click({button:'right'});assert.equal(await page.locator('#accountMenu').isVisible(),false);
    await lolCard.locator('.acct-favorite').click();
    await page.waitForFunction(()=>document.querySelector('#lolCards .acct-favorite').getAttribute('aria-pressed')==='true');
    await fixtureLolClipboard('123456----late clipboard');
    await page.evaluate(()=>{delete window.backupFixture.releaseClipboard;window.backupFixture.holdClipboard=true;});
    await page.locator('#recognizeLolAccount').click();
    await page.waitForFunction(()=>typeof window.backupFixture.releaseClipboard==='function');
    await lolCard.getByRole('button',{name:'编辑 lol_fixture'}).click();
    await page.evaluate(()=>{const f=window.backupFixture;f.holdClipboard=false;f.releaseClipboard();delete f.releaseClipboard;});
    await page.waitForFunction(()=>!lolRecognizeBusy);
    assert.equal(await page.locator('#lolUser').evaluate(n=>n.readOnly),true);
    assert.equal(await page.locator('#lolPass').inputValue(),'Visible<&>password','A late recognition cannot replace the selected account editor');
    assert.equal(await page.locator('#recognizeLolAccount').isHidden(),true,'Editing an existing LOL account hides clipboard recognition');
    await fixtureLolClipboard('different----must-not-replace');
    assert.equal(await page.locator('#lolUser').inputValue(),'lol_fixture');
    assert.equal(await page.locator('#recognizeLolAccount').isHidden(),true);
    await page.locator('#lolPass').fill('Updated visible password');
    await page.evaluate(()=>{window.backupFixture.emit('lol-accounts-changed',null);});
    assert.equal(await page.locator('#lolPass').inputValue(),'Updated visible password','Polling must preserve the draft');
    await page.locator('#lolSaveAccount').click();
    await page.waitForFunction(()=>document.querySelector('#lolCards').textContent.includes('Updated visible password'));
    assert.equal(await lolCard.locator('.acct-favorite').getAttribute('aria-pressed'),'true');
    await page.evaluate(()=>window.backupFixture.failLolAccount=true);
    await lolCard.locator('.acct-favorite').click();
    await page.waitForFunction(()=>document.querySelector('#tkTxt').textContent.includes('fixture LOL save failure'));
    assert.equal(await lolCard.locator('.acct-favorite').getAttribute('aria-pressed'),'true','Failed writes never change the shown favorite');
    await page.evaluate(()=>window.backupFixture.failLolAccount=false);
    await lolCard.locator('.acct-favorite').click();
    await page.waitForFunction(()=>document.querySelector('#lolCards .acct-favorite').getAttribute('aria-pressed')==='false');
    const lolBeforeFill=await page.evaluate(()=>({
      accounts:structuredClone(window.backupFixture.lolAccounts),backup:structuredClone(window.backupFixture.lolSnapshot),
      saves:window.backupFixture.calls.filter(c=>c.command==='lol_account_save').length,
      syncs:window.backupFixture.calls.filter(c=>c.command==='lol_backup_sync').length,copied:window.backupFixture.copied
    }));
    await page.locator('#lolUser').fill('unsaved_lol_fixture');await page.locator('#lolPass').fill('Unsaved fixture password');
    await page.mouse.move(10,10);
    await page.waitForFunction(()=>getComputedStyle(document.querySelector('#lolCards .lol-fill-action')).opacity==='0');
    assert.equal(await lolCard.locator('.lol-fill-action').evaluate(n=>getComputedStyle(n).pointerEvents),'none');
    await lolCard.hover();
    await page.waitForFunction(()=>{const style=getComputedStyle(document.querySelector('#lolCards .lol-fill-action'));return style.opacity==='1'&&style.transform==='matrix(1, 0, 0, 1, 0, 0)';});
    assert.equal(await lolCard.locator('.lol-fill-action').evaluate(n=>getComputedStyle(n).transform),'matrix(1, 0, 0, 1, 0, 0)','Fill slides left into the row');
    await page.mouse.move(10,10);await lolCard.focus();
    await page.waitForFunction(()=>getComputedStyle(document.querySelector('#lolCards .lol-fill-action')).opacity==='1');
    assert.equal(await lolCard.locator('.lol-fill-action').evaluate(n=>getComputedStyle(n).pointerEvents),'auto','Keyboard focus also exposes fill');
    await page.evaluate(()=>{window.backupFixture.holdLolFill=true;});
    await lolCard.getByRole('button',{name:'填入 WeGame lol_fixture'}).click();
    await page.waitForFunction(()=>typeof window.backupFixture.releaseLolFill==='function');
    await page.mouse.move(10,10);await page.locator('#nav-lol').focus();
    assert.equal(await lolCard.locator('.lol-fill').textContent(),'填入中…');
    assert.equal(await lolCard.locator('.lol-fill-action').evaluate(n=>getComputedStyle(n).opacity),'1','In-flight fill stays visible after hover and focus leave');
    assert.equal(await page.locator('#lolCards button:not(:disabled)').count(),0);
    assert.equal(await page.locator('#lolSaveAccount').isDisabled(),true);
    await page.evaluate(()=>{fillLolWeGame(lolAccounts[0]);lolAccountAction('favorite',lolAccounts[0]);renderLolAccounts();});
    assert.equal(await lolCard.locator('.lol-fill').isDisabled(),true);
    assert.deepEqual(await page.evaluate(()=>window.backupFixture.calls.filter(c=>c.command==='lol_account_fill_wegame').map(c=>c.args)),[{accountName:'lol_fixture'}],'Fill sends only the saved account key and rejects duplicate requests');
    await page.evaluate(()=>{const f=window.backupFixture;f.holdLolFill=false;f.releaseLolFill();delete f.releaseLolFill;});
    await page.waitForFunction(()=>!lolAccountBusy);
    assert.match(await page.locator('#tkTxt').textContent(),/账号密码已发送到 WeGame，请核对后手动登录/);
    assert.equal(await page.locator('#ticker').evaluate(n=>n.classList.contains('ok')),true,'Completed credential input retains manual-login guidance');
    assert.equal(await page.locator('#lolUser').inputValue(),'unsaved_lol_fixture');
    assert.equal(await page.locator('#lolPass').inputValue(),'Unsaved fixture password');
    await page.evaluate(()=>{window.backupFixture.failLolFill=true;});
    await lolCard.hover();await lolCard.getByRole('button',{name:'填入 WeGame lol_fixture'}).click();
    await page.waitForFunction(()=>document.querySelector('#tkTxt').textContent.includes('fixture WeGame password input unavailable'));
    assert.equal(await lolCard.locator('.lol-fill').isEnabled(),true,'Failure releases the fill guard for retry');
    assert.deepEqual(await page.evaluate(()=>({
      accounts:structuredClone(window.backupFixture.lolAccounts),backup:structuredClone(window.backupFixture.lolSnapshot),
      saves:window.backupFixture.calls.filter(c=>c.command==='lol_account_save').length,
      syncs:window.backupFixture.calls.filter(c=>c.command==='lol_backup_sync').length,copied:window.backupFixture.copied
    })),lolBeforeFill,'Fill does not save accounts, sync backups or copy credentials');
    await page.evaluate(()=>{window.backupFixture.failLolFill=false;});
    await page.evaluate(()=>{window.backupFixture.unknownLolFill=true;});
    await lolCard.hover();await lolCard.getByRole('button',{name:'填入 WeGame lol_fixture'}).click();
    await page.waitForFunction(()=>document.querySelector('#tkTxt').textContent.includes('未收到可确认的填入结果'));
    assert.equal(await page.locator('#ticker').evaluate(n=>n.classList.contains('err')),true,'Unknown IPC response cannot be treated as successful fill');
    await page.evaluate(()=>{window.backupFixture.unknownLolFill=false;});
    await page.locator('#lolUser').fill('');await page.locator('#lolPass').fill('');
    await lolCard.hover();await page.screenshot({path:path.resolve(__dirname,'../target/lol-fill-hover-ui.png'),animations:'disabled'});
    console.log('PASS LOL WeGame fill: hover/focus slide, persistent busy action, account-key-only IPC, reentry guard, manual login and failure recovery');
    // A fill request can offer setup, but must never install or retry input on its own.
    const componentCalls=async command=>page.evaluate(command=>window.backupFixture.calls.filter(c=>c.command===command).length,command);
    assert.equal(await componentCalls('wegame_component_install'),0,'Startup and ordinary fills never install a driver');
    await page.evaluate(()=>window.backupFixture.missingWeGameComponent=true);
    await lolCard.getByRole('button',{name:'填入 WeGame lol_fixture'}).click();
    await page.waitForFunction(()=>document.querySelector('#wegameComponentMask').classList.contains('show')&&!wegameComponentBusy);
    assert.equal(await componentCalls('wegame_component_install'),0,'Missing driver opens the prompt without installation');
    assert.match(await page.locator('#wegameComponentIntro').textContent(),/安装包已内置/);
    assert.equal(await page.locator('#installWeGameComponent').isEnabled(),true);
    assert.equal(await page.locator('#wegameComponentDownload').getAttribute('href'),'https://github.com/Ryochan7/FakerInput/releases/download/v0.1.1/FakerInput_Setup_0.1.1_x64.msi');
    await page.locator('#wegameComponentDownload').click();
    assert.deepEqual(await page.evaluate(()=>window.backupFixture.calls.filter(c=>c.command==='wegame_component_open_link').at(-1).args),{link:'download'});
    await page.locator('#wegameComponentSource').click();
    assert.deepEqual(await page.evaluate(()=>window.backupFixture.calls.filter(c=>c.command==='wegame_component_open_link').at(-1).args),{link:'source'});
    await page.locator('#installWeGameComponent').focus();await page.keyboard.press('Tab');
    assert.equal(await page.locator('#closeWeGameComponent').evaluate(n=>n===document.activeElement),true,'Component dialog traps keyboard focus');
    await page.screenshot({path:path.resolve(__dirname,'../target/wegame-component-missing-ui.png'),animations:'disabled'});
    assert.equal(await page.locator('#wegameComponentMask .modal').evaluate(n=>{const b=n.getBoundingClientRect();return b.x>=0&&b.y>=0&&b.right<=innerWidth&&b.bottom<=innerHeight;}),true);
    await page.keyboard.press('Escape');
    assert.equal(await page.locator('#wegameComponentMask').isVisible(),false);
    assert.equal(await componentCalls('wegame_component_install'),0,'Dismiss never installs');
    await lolCard.hover();await lolCard.getByRole('button',{name:'填入 WeGame lol_fixture'}).click();
    await page.waitForFunction(()=>!wegameComponentBusy&&!lolAccountBusy);
    const fillCountBeforeSetup=await componentCalls('lol_account_fill_wegame');
    await page.evaluate(()=>{const f=window.backupFixture;f.holdComponentInstall=true;f.failComponentInstall=true;});
    await page.locator('#installWeGameComponent').click();
    await page.waitForFunction(()=>typeof window.backupFixture.releaseComponentInstall==='function');
    assert.equal(await page.locator('#closeWeGameComponent').isDisabled(),true);
    await page.keyboard.press('Escape');
    assert.equal(await page.locator('#wegameComponentMask').isVisible(),true,'System installer cancellation stays with Windows');
    await page.evaluate(()=>{installWeGameComponent();fillLolWeGame(lolAccounts[0]);});
    assert.equal(await componentCalls('wegame_component_install'),1,'Duplicate install requests are rejected');
    assert.equal(await componentCalls('lol_account_fill_wegame'),fillCountBeforeSetup,'Input cannot run during installation');
    await page.evaluate(()=>{const f=window.backupFixture;f.holdComponentInstall=false;f.releaseComponentInstall();delete f.releaseComponentInstall;});
    await page.waitForFunction(()=>!wegameComponentBusy);
    assert.match(await page.locator('#wegameComponentStatus').textContent(),/已取消 Windows 授权/);
    assert.equal(await page.locator('#installWeGameComponent').isEnabled(),true,'Cancelled setup can be retried');
    await page.evaluate(()=>{const f=window.backupFixture;f.failComponentInstall=false;f.unknownComponentInstall=true;});
    await page.locator('#installWeGameComponent').click();await page.waitForFunction(()=>!wegameComponentBusy);
    assert.match(await page.locator('#wegameComponentStatus').textContent(),/未收到可确认的安装结果/);
    await page.evaluate(()=>window.backupFixture.unknownComponentInstall=false);
    await page.locator('#installWeGameComponent').click();await page.waitForFunction(()=>!wegameComponentBusy);
    assert.match(await page.locator('#wegameComponentStatus').textContent(),/组件已就绪/);
    assert.equal(await page.locator('#installWeGameComponent').isHidden(),true);
    assert.equal(await componentCalls('lol_account_fill_wegame'),fillCountBeforeSetup,'Installation completion never sends credentials automatically');
    await page.locator('#dismissWeGameComponent').click();
    await lolCard.hover();await lolCard.getByRole('button',{name:'填入 WeGame lol_fixture'}).click();
    await page.waitForFunction(()=>!lolAccountBusy);
    assert.match(await page.locator('#tkTxt').textContent(),/账号密码已发送/);
    await page.evaluate(()=>{location.hash='about';});await page.waitForFunction(()=>document.querySelector('#page-about').classList.contains('show'));
    await page.locator('#openWeGameComponent').click();await page.waitForFunction(()=>!wegameComponentBusy);
    assert.equal(await page.locator('#installWeGameComponent').isHidden(),true,'Installed driver is not reinstalled');
    await page.locator('#wegameComponentMask summary').click();
    assert.match(await page.locator('#wegameComponentLicense').textContent(),/Travis Nickles/);
    await page.locator('#wegameComponentMask summary').click();
    await page.screenshot({path:path.resolve(__dirname,'../target/wegame-component-ready-ui.png'),animations:'disabled'});
    await page.evaluate(()=>{const f=window.backupFixture;f.missingWeGameComponent=true;});
    await page.locator('#checkWeGameComponent').click();await page.waitForFunction(()=>!wegameComponentBusy);
    await page.evaluate(()=>window.backupFixture.componentRestart=true);
    await page.locator('#installWeGameComponent').click();await page.waitForFunction(()=>!wegameComponentBusy);
    assert.match(await page.locator('#wegameComponentStatus').textContent(),/需要重启 Windows/);
    assert.equal(await page.locator('#installWeGameComponent').isHidden(),true,'Restart-required cannot be shown as ready');
    await page.evaluate(()=>{const f=window.backupFixture;f.componentRestart=false;f.failComponentCheck=true;});
    await page.locator('#checkWeGameComponent').click();await page.waitForFunction(()=>!wegameComponentBusy);
    assert.match(await page.locator('#wegameComponentStatus').textContent(),/fixture component busy/);
    assert.equal(await page.locator('#installWeGameComponent').isDisabled(),true,'Busy or incompatible drivers do not offer reinstallation');
    await page.evaluate(()=>{const f=window.backupFixture;f.failComponentCheck=false;f.unknownComponentCheck=true;});
    await page.locator('#checkWeGameComponent').click();await page.waitForFunction(()=>!wegameComponentBusy);
    assert.match(await page.locator('#wegameComponentStatus').textContent(),/未收到可确认的组件状态/);
    await page.evaluate(()=>{const f=window.backupFixture;f.unknownComponentCheck=false;f.holdComponentCheck=true;});
    await page.locator('#checkWeGameComponent').click();await page.waitForFunction(()=>typeof window.backupFixture.releaseComponentCheck==='function');
    await page.locator('#dismissWeGameComponent').click();
    await page.evaluate(()=>{const f=window.backupFixture;f.holdComponentCheck=false;f.releaseComponentCheck();delete f.releaseComponentCheck;});
    assert.equal(await page.locator('#wegameComponentMask').isVisible(),false,'Late detection cannot reopen a closed dialog');
    await page.evaluate(()=>location.hash='lol');await page.waitForFunction(()=>document.querySelector('#page-lol').classList.contains('show'));
    console.log('PASS bundled WeGame component: missing prompt, explicit install, links, focus, cancel/retry, reentry, success, reboot, blocked state and stale detection');
    await page.evaluate(()=>{
      const f=window.backupFixture;f.lolAccounts.push(...Array.from({length:7},(_,i)=>({account_name:'lol_example_'+i,password:'visible-password-'+i,favorite:i===0})));
      f.lolSnapshot.queue=f.lolAccounts.map(a=>({account:a.account_name}));f.lolSnapshot.state_version++;
      f.emit('lol-accounts-changed',null);f.emit('guard-stats',{count:12,elapsed_ms:75000});
    });
    await page.waitForFunction(()=>document.querySelectorAll('#lolCards .lol-account').length===8);
    assert.equal(await page.locator('#lolCards').evaluate(n=>n.scrollHeight>n.clientHeight),true);
    assert.equal(await page.locator('#lolCards').evaluate(n=>n.getBoundingClientRect().bottom<=document.querySelector('#ticker').getBoundingClientRect().top),true);
    await page.screenshot({path:path.resolve(__dirname,'../target/lol-accounts-ui.png')});
    await page.locator('#lolCards').evaluate(n=>n.scrollTop=n.scrollHeight);
    assert.ok(await page.locator('#lolCards').evaluate(n=>n.scrollTop)>0);
    await page.locator('#lolUser').fill('z_newest_fixture');await page.locator('#lolPass').fill('Newest fixture password');
    await page.locator('#lolSaveAccount').click();
    await page.waitForFunction(()=>document.querySelectorAll('#lolCards .lol-account').length===9);
    assert.match(await page.locator('#lolCards .lol-account').first().textContent(),/z_newest_fixture/);
    assert.equal(await page.locator('#lolCards').evaluate(n=>n.scrollTop),0,'A newly added account is immediately visible at the top');
    await page.locator('#lolCards .lol-account').first().getByRole('button',{name:'删除 z_newest_fixture'}).click();
    await page.waitForFunction(()=>document.querySelectorAll('#lolCards .lol-account').length===8);
    console.log('PASS LOL new accounts prepend and scroll to the top');
    await page.locator('#openLolBackup').click();
    await page.waitForFunction(()=>document.querySelector('#lolBackupPath').value==='/backup/lol-accounts.txt');
    const steamConfig=await page.evaluate(()=>structuredClone(window.backupFixture.snapshot.config));
    await page.locator('#lolBackupPath').fill('/backup/lol-final.txt');
    await page.locator('#lolBackupEnabled').click();
    await page.locator('#lolBackupTargetTest').click();
    await page.waitForFunction(()=>document.querySelector('#lolBackupTargetTestLight').dataset.state==='passed');
    await page.locator('#lolBackupTargetSave').click();
    await page.waitForFunction(()=>window.backupFixture.lolSnapshot.config.remote_path==='/backup/lol-final.txt');
    assert.equal(await page.evaluate(()=>window.backupFixture.lolSnapshot.config.enabled),true);
    assert.deepEqual(await page.evaluate(()=>window.backupFixture.snapshot.config),steamConfig,'Updating LOL target does not change the Steam target or common connection');
    await page.waitForFunction(()=>!destinationForms.lol.busy);
    await page.locator('#lolBackupMask .modal-body').evaluate(n=>n.scrollTop=0);
    await page.screenshot({path:path.resolve(__dirname,'../target/lol-backup-settings-ui.png'),animations:'disabled'});
    await page.waitForFunction(()=>document.querySelectorAll('#lolBackupQueueList .backup-account').length===8);
    await page.screenshot({path:path.resolve(__dirname,'../target/lol-backup-queue-ui.png'),animations:'disabled'});
    await page.evaluate(()=>window.backupFixture.failLolSync=true);
    await page.locator('#lolBackupQueueList .backup-account').first().getByRole('button',{name:'同步',exact:true}).click();
    await page.waitForFunction(()=>document.querySelector('#lolBackupFeedback').textContent.includes('fixture LOL network failure'));
    assert.equal(await page.locator('#lolBackupQueueList .backup-account').count(),8,'A failed sync keeps the queue');
    await page.evaluate(()=>window.backupFixture.failLolSync=false);
    await page.locator('#lolBackupQueueList .backup-account').first().getByRole('button',{name:'同步',exact:true}).click();
    await page.waitForFunction(()=>document.querySelectorAll('#lolBackupQueueList .backup-account').length===7);
    assert.equal(await page.evaluate(()=>window.backupFixture.calls.filter(c=>c.command==='lol_backup_sync').at(-1).args.account),'lol_fixture');
    await page.locator('#lolBackupSync').click();
    await page.waitForFunction(()=>document.querySelectorAll('#lolBackupQueueList .backup-account').length===0);
    await page.locator('#closeLolBackup').click();
    await lolCard.getByRole('button',{name:'删除 lol_fixture'}).click();
    await page.waitForFunction(()=>document.querySelectorAll('#lolCards .lol-account').length===7);
    console.log('PASS LOL plaintext accounts: add/edit/delete, favorites, independent targets and single/all sync, failures, overflow layout');

    // ========== 新增自动化回归套件（Obsidian Precision + LOL 自动化工具 + 全应用 P0/P1 清零） ==========

    // 1. LOL 账号复制菜单（独立于 Steam #accountMenu）
    const firstLolCard = page.locator('#lolCards .lol-account').first();
    await firstLolCard.click({ button: 'right' });
    assert.equal(await page.locator('#accountMenu').isVisible(), false);
    await firstLolCard.locator('.lol-copy-btn').click();
    await page.locator('#lolCopyMenu').waitFor({ state: 'visible' });
    await page.locator('#lolCopyMenu [data-lol-copy="account"]').click();
    await page.waitForFunction(() => window.backupFixture.copied === 'lol_example_0');
    await firstLolCard.locator('.lol-copy-btn').click();
    await page.locator('#lolCopyMenu [data-lol-copy="password"]').click();
    await page.waitForFunction(() => window.backupFixture.copied === 'visible-password-0');
    console.log('PASS LOL account copy menu copies credentials cleanly without opening Steam context menu');

    // 2. LOL 配置守护启停、一体化统计条与 guard-error 自动恢复
    await page.evaluate(() => { window.backupFixture.status.lol_guard_on = false; setGuardUI(false); });
    await page.locator('#lolBtn').click();
    await page.waitForFunction(() => document.querySelector('#lolBtn').classList.contains('on'));
    assert.equal(await page.locator('#lolStats').isVisible(), true);
    await page.evaluate(() => window.backupFixture.emit('guard-stats', { count: 128, elapsed_ms: 90000 }));
    await page.waitForFunction(() => document.querySelector('#cnt').textContent === '128');
    assert.equal(await page.locator('#dur').textContent(), '00:01:30');
    await page.evaluate(() => window.backupFixture.emit('guard-error', { message: '模拟配置文件只读' }));
    await page.waitForFunction(() => !document.querySelector('#lolBtn').classList.contains('on'));
    assert.match(await page.locator('#tkTxt').textContent(), /守护已停止：模拟配置文件只读/);
    await page.locator('#lolBtn').click();
    await page.waitForFunction(() => document.querySelector('#lolBtn').classList.contains('on'));
    await page.locator('#lolBtn').click();
    await page.waitForFunction(() => !document.querySelector('#lolBtn').classList.contains('on'));
    assert.match(await page.locator('#tkTxt').textContent(), /累计覆盖 42 次/);
    console.log('PASS LOL config guard toggle, stats strip and guard-error recovery');

    // 3. LOL 自动化工具全链路（三态、双视口零溢出不重叠、预算沙盘、确认卡与永恒星碑保护、2列抽屉动态筛选、队列提效、去重、停止防回弹、回执卡、异常清理）
    await page.locator('#openLolTools').click();
    await page.waitForFunction(() => document.querySelector('#page-lol-tools').classList.contains('show'));
    // 断连态：显示离线提示与已缓存数，禁用执行按钮
    assert.equal(await page.locator('#lolToolsConnWarn').isVisible(), true);
    assert.equal(await page.locator('#lolToolsConnWarn').getAttribute('data-state'), 'disconnected');
    assert.match(await page.locator('#ltBuySub').textContent(), /已缓存 8 位/);
    assert.equal(await page.locator('#ltBuyBtn').isDisabled(), true);

    // 启动中态（launching）
    await page.evaluate(async () => {
      const f = window.backupFixture;
      f.lolTools.client_state = 'launching';
      f.lolTools.client_connected = false;
      f.lolTools.client_error = '大厅尚未就绪';
      await refreshLolTools();
    });
    assert.equal(await page.locator('#lolToolsConnWarn').getAttribute('data-state'), 'launching');
    assert.match(await page.locator('#lolToolsConnWarn').textContent(), /大厅尚未就绪/);

    // 连通就绪态（ready）：自动同步 clientRunning=true，即使 game-active 未推送也可用
    await page.evaluate(async () => {
      const f = window.backupFixture;
      f.lolTools.client_state = 'ready';
      f.lolTools.client_connected = true;
      f.lolTools.client_error = null;
      f.lolTools.blue_essence = 5000;
      f.lolTools.orange_essence = 123456;
      await refreshLolTools();
    });
    assert.equal(await page.locator('#lolToolsConnWarn').isHidden(), true);
    assert.equal(await page.locator('#ltBuyBtn').isEnabled(), true);
    assert.match(await page.locator('#ltBuySub').textContent(), /未拥有 7 位/);

    // 480x660 与 540x680 双视口零横向溢出 + 双层顶栏绝对不重叠校验
    for (const vp of [{ width: 480, height: 660 }, { width: 540, height: 680 }]) {
      await page.setViewportSize(vp);
      const layout = await page.evaluate(() => {
        const pageEl = document.querySelector('#page-lol-tools');
        const topbar = document.querySelector('.lt-topbar');
        const assetRect = document.querySelector('.lt-asset-row').getBoundingClientRect();
        const actRect = document.querySelector('.lt-top-actions').getBoundingClientRect();
        const btns = [...document.querySelectorAll('.lt-top-actions button')].map(b => b.getBoundingClientRect());
        const noBtnOverlap = btns[0].right <= btns[1].left + 1 && btns[1].right <= btns[2].left + 1;
        return {
          pageNoOverflow: pageEl.scrollWidth <= pageEl.clientWidth,
          topbarNoOverflow: topbar.scrollWidth <= topbar.clientWidth,
          rowsSeparated: assetRect.bottom <= actRect.top + 1,
          noBtnOverlap
        };
      });
      assert.deepEqual(layout, { pageNoOverflow: true, topbarNoOverflow: true, rowsSeparated: true, noBtnOverlap: true },
        `LOL tools layout must never overflow or overlap at ${vp.width}x${vp.height}`);
    }
    await page.setViewportSize({ width: 480, height: 660 });

    // 优先队列提效：移除「已拥有」展示标记与清理按钮（购买时后端自动跳过已拥有）+ 置顶 + 上下移焦点恢复 + 预算沙盘与防攒钱策略
    assert.equal(await page.locator('#ltCleanOwned').count(), 0, '#ltCleanOwned must be removed');
    assert.equal(await page.locator('#ltOnlyUnowned').count(), 0, '#ltOnlyUnowned must be removed');
    // 队列含已拥有的安妮(id=1)：不显「已拥有」徽标、无 .is-owned 淡化类；未开防攒钱策略时无重复「差 X BE」灰胶囊
    assert.equal(await page.locator('#ltPriorityList .lt-owned-tag').count(), 0);
    assert.equal(await page.locator('#ltPriorityList .lt-prio-item.is-owned').count(), 0);
    assert.equal(await page.locator('#ltPriorityList').evaluate(el => el.textContent.includes('已拥有')), false);
    assert.equal(await page.locator('#ltPriorityList .lt-plan-tag.short').count(), 0, 'Shortfall pills must stay hidden when stopOnUnaffordable is off');
    // 校验优先队列行含 26x26 小头像与 4 枚 12x12 内联矢量 SVG 微按钮，以及前 3 序号微强调
    assert.equal(await page.locator('#ltPriorityList .lt-prio-item').first().locator('.lt-prio-ava').count(), 1);
    assert.equal(await page.locator('#ltPriorityList .lt-prio-item').first().locator('.lt-prio-idx.top3').count(), 1);
    assert.equal(await page.locator('#ltPriorityList .lt-prio-item').first().locator('.lt-mini-btns button svg').count(), 4);
    // 移除安妮(1)保留 [157, 103] 验证排序、防攒钱策略阻断徽标与买英雄确认卡
    await page.locator('#ltPriorityList .lt-prio-item[data-id="1"] button[data-act="del"]').click();
    assert.deepEqual(await page.evaluate(() => [...lolToolsState.priority]), [157, 103]);
    // 亚索(4800)可买 + 阿狸(6300)买不起，开启“买不起优先即停”并将阿狸置顶 -> 预计可买降为 0 且首位阻断行显「差 X BE」
    await page.locator('#ltPriorityList .lt-prio-item[data-id="103"] button[data-act="top"]').click();
    assert.deepEqual(await page.evaluate(() => [...lolToolsState.priority]), [103, 157]);
    // 下移阿狸并验证焦点保留在阿狸行按钮上
    await page.locator('#ltPriorityList .lt-prio-item').first().locator('button[data-act="down"]').click();
    assert.equal(await page.evaluate(() => document.activeElement?.closest('.lt-prio-item')?.dataset.id), '103');
    // 再把阿狸置顶，打开防攒钱策略
    await page.locator('#ltPriorityList .lt-prio-item[data-id="103"] button[data-act="top"]').click();
    await page.locator('#ltStopUnaffordable').click();
    assert.match(await page.locator('#ltBudgetSummary').textContent(), /停止扣费/);
    assert.equal(await page.locator('#ltPriorityList .lt-prio-item[data-id="103"] .lt-plan-tag.short').count(), 1, 'Blocker row must show shortfall pill when stopOnUnaffordable is on');
    assert.match(await page.locator('#ltPriorityList .lt-prio-item[data-id="103"] .lt-plan-tag.short').textContent(), /差 1,300 BE/);
    assert.equal(await page.locator('#ltPriorityList .lt-prio-item[data-id="157"] .lt-plan-tag.short').count(), 0, 'Non-blocker rows must not repeat shortfall pill');
    await page.evaluate(() => flushLolToolsConfig());
    const lastCfgCall = await page.evaluate(() => window.backupFixture.calls.filter(c => c.command === 'lol_tools_save_config').at(-1).args);
    assert.equal(lastCfgCall.stopOnUnaffordablePriority, true);
    // 关回防攒钱策略以便验证买英雄确认卡
    await page.locator('#ltStopUnaffordable').click();
    assert.match(await page.locator('#ltBudgetSummary').textContent(), /预计可买 1 位/);
    assert.equal(await page.locator('#ltPriorityList .lt-plan-tag.short').count(), 0);

    // 一键直达且无「刷新数据」按钮与二次确认弹窗：转蓝 / 转橙 / 买英雄单击立即启动
    assert.equal(await page.locator('#lolToolsRefresh').count(), 0, '#lolToolsRefresh must be removed');
    assert.equal(await page.locator('#ltConfirmCard').count(), 0, '#ltConfirmCard must be removed');

    await page.locator('#ltDisenchantBeBtn').click();
    await page.waitForFunction(() => window.backupFixture.calls.some(c => c.command === 'lol_tools_disenchant_be'));
    await page.locator('#ltDismissResultBtn').click();
    assert.equal(await page.locator('#ltProgressBox').isHidden(), true);

    await page.locator('#ltDisenchantOeBtn').click();
    await page.waitForFunction(() => window.backupFixture.calls.some(c => c.command === 'lol_tools_disenchant_oe'));
    assert.deepEqual(await page.evaluate(() => window.backupFixture.calls.filter(c => c.command === 'lol_tools_disenchant_oe').at(-1).args),
      { skipStatstones: false });
    // 关闭本次完成回执卡
    await page.locator('#ltDismissResultBtn').click();
    assert.equal(await page.locator('#ltProgressBox').isHidden(), true);

    // 紧凑正方形头像选人抽屉：拼音/shortChampName 修复、无「已拥有」标记与筛选、动态价格档位单行横滑、角色定位、双向点击切换、排位角标不错位、120 英雄滚动防压扁、Enter 快速入队、isComposing 忽略 Esc
    assert.equal(await page.evaluate(() => ltCharPinyin('蝙')), 'bian');
    assert.equal(await page.evaluate(() => shortChampName({ name: 'Lee Sin' })), 'Lee Sin');
    assert.equal(await page.evaluate(() => shortChampName({ name: '疾风剑豪 亚索' })), '亚索');
    await page.locator('#ltOpenPicker').click();
    await page.locator('#ltPickerDrawer').waitFor({ state: 'visible' });
    assert.equal(await page.locator('#ltChampCandidates').evaluate(n => n.scrollWidth <= n.clientWidth), true);
    const avatarGrid = await page.locator('#ltChampCandidates').evaluate(n => {
      const cols = getComputedStyle(n).gridTemplateColumns.trim().split(/\s+/).filter(Boolean).length;
      const first = n.querySelector('.lt-cand');
      const box = first ? first.querySelector('.lt-ava-box') : null;
      const nameEl = first ? first.querySelector('.lt-ava-name') : null;
      const boxRect = box ? box.getBoundingClientRect() : null;
      const nameRect = nameEl ? nameEl.getBoundingClientRect() : null;
      return {
        cols,
        boxSquare: boxRect ? (Math.abs(boxRect.width - boxRect.height) <= 1 && boxRect.height >= 52) : false,
        nameBelowBox: (boxRect && nameRect) ? nameRect.top >= boxRect.bottom - 1 : false,
        hasImg: !!(first && first.querySelector('.lt-ava-img')),
        hasFallback: !!(first && first.querySelector('.lt-ava-fb')),
        hasNameText: !!(nameEl && nameEl.textContent.trim().length > 0),
        hasAnyOwnedWord: n.textContent.includes('已有'),
      };
    });
    assert.ok(avatarGrid.cols >= 5, `Expected compact square icon grid (>= 5 cols at 480px), got ${avatarGrid.cols}`);
    assert.equal(avatarGrid.boxSquare, true, 'Candidate .lt-ava-box must be a fixed square >= 52px');
    assert.equal(avatarGrid.nameBelowBox, true, 'Candidate short name must sit cleanly below the square avatar');
    assert.equal(avatarGrid.hasImg, true, 'Candidate avatar card must render icon img');
    assert.equal(avatarGrid.hasFallback, true, 'Candidate avatar card must provide offline fallback');
    assert.equal(avatarGrid.hasNameText, true, 'Candidate card must show short name below avatar');
    assert.equal(avatarGrid.hasAnyOwnedWord, false, 'Candidate grid must not display owned labels');
    // 多价格档位时筛选条保持单行紧凑横滑（高 <= 26px）且不撑破抽屉
    const filterRowMetrics = await page.evaluate(() => {
      const drawer = document.querySelector('#ltPickerDrawer');
      const row = drawer.querySelector('.lt-filter-row');
      return { drawerNoOverflow: drawer.scrollWidth <= drawer.clientWidth, rowHeight: row.getBoundingClientRect().height };
    });
    assert.equal(filterRowMetrics.drawerNoOverflow, true);
    assert.ok(filterRowMetrics.rowHeight <= 26, 'Price filter row must stay single-line without compressing candidate list');
    // 动态价格芯片必须包含样本里的特殊价格 7800，且默认显示全部英雄（含安妮 id=1，价格 450）
    assert.equal(await page.locator('#ltPriceChips button[data-price="7800"]').count(), 1);
    assert.equal(await page.locator('#ltChampCandidates .lt-cand[data-id="1"]').count(), 1);
    assert.equal(await page.locator('#ltChampCandidates .lt-cand[data-id="1"] .lt-ava-price').textContent(), '450');
    // 校验已选排位角标严格包含在各自 .lt-ava-box 内且数字与队列顺序一致，且横向已选条 #ltDrawerQueueStrip 可见
    assert.equal(await page.locator('#ltDrawerQueueStrip').isVisible(), true);
    assert.deepEqual(
      await page.locator('#ltDrawerQueueStrip .lt-dq-item').evaluateAll(els => els.map(el => Number(el.dataset.id))),
      [103, 157]
    );
    const ordCheck = await page.evaluate(() => {
      const items = [...document.querySelectorAll('#ltChampCandidates .lt-cand.in-queue')];
      return items.map(el => {
        const box = el.querySelector('.lt-ava-box').getBoundingClientRect();
        const ord = el.querySelector('.lt-ava-ord').getBoundingClientRect();
        return {
          id: Number(el.dataset.id),
          text: el.querySelector('.ord-num').textContent.trim(),
          inside: ord.left >= box.left - 0.5 && ord.right <= box.right + 0.5 && ord.top >= box.top - 0.5 && ord.bottom <= box.bottom + 0.5,
        };
      });
    });
    assert.equal(ordCheck.length, 2);
    assert.equal(ordCheck.find(x => x.id === 103).text, '1');
    assert.equal(ordCheck.find(x => x.id === 157).text, '2');
    assert.ok(ordCheck.every(x => x.inside), 'Selected order badge must stay strictly inside its .lt-ava-box');
    // 角色定位筛选：射手只剩斯莫德(901)
    await page.locator('#ltRoleChips button[data-role="marksman"]').click();
    assert.equal(await page.locator('#ltChampCandidates .lt-cand').count(), 1);
    await page.locator('#ltRoleChips button[data-role="all"]').click();
    // 动态价格筛选：3150 只剩永恩(777)，搜索框按 Enter 快速入队 -> 排位第 3
    await page.locator('#ltPriceChips button[data-price="3150"]').click();
    await page.locator('#ltChampSearch').focus();
    await page.keyboard.press('Enter');
    assert.deepEqual(await page.evaluate(() => [...lolToolsState.priority]), [103, 157, 777]);
    assert.equal(await page.locator('#ltChampCandidates .lt-cand[data-id="777"] .ord-num').textContent(), '3');
    // 双向点击：再次点击已选卡片 777 直接移出队列；点击横向已选条中的 157 移出并重算
    await page.locator('#ltChampCandidates .lt-cand[data-id="777"]').click();
    assert.deepEqual(await page.evaluate(() => [...lolToolsState.priority]), [103, 157]);
    await page.locator('#ltPriceChips button[data-price="all"]').click();
    await page.locator('#ltDrawerQueueStrip .lt-dq-item[data-id="157"]').click();
    assert.deepEqual(await page.evaluate(() => [...lolToolsState.priority]), [103]);
    assert.equal(await page.locator('#ltChampCandidates .lt-cand[data-id="103"] .ord-num').textContent(), '1');
    // 补回 157 便于后续流程；并注入 120 位英雄在双视口下强制滚动验证零压扁、零重叠、角标不错位
    await page.locator('#ltChampCandidates .lt-cand[data-id="157"]').click();
    assert.deepEqual(await page.evaluate(() => [...lolToolsState.priority]), [103, 157]);
    for (const vp of [{ width: 480, height: 660 }, { width: 540, height: 680 }]) {
      await page.setViewportSize(vp);
      const scrollMetrics = await page.evaluate(() => {
        const origChamps = lolToolsState.champions;
        const origPrio = [...lolToolsState.priority];
        const extras = Array.from({ length: 112 }, (_, i) => ({
          id: 2000 + i, name: `测试英雄${i} 英雄${i}`, tags: ['Fighter'], be_price: [450, 1350, 3150, 4800][i % 4], original_price: 3150, owned: false
        }));
        lolToolsState.champions = enrichChampions([...origChamps, ...extras]);
        lolToolsState.priority = [103, 157, 2000, 2005, 2012, 2025, 2040, 2060, 2080, 2100, 2110];
        renderLolCandidates({ resetCandScroll: true });
        const grid = document.querySelector('#ltChampCandidates');
        const checkState = () => {
          const cards = [...grid.querySelectorAll('.lt-cand')];
          const boxes = cards.map(c => c.querySelector('.lt-ava-box').getBoundingClientRect());
          const rows = new Map();
          for (const c of cards) {
            const r = c.getBoundingClientRect();
            const key = Math.round(r.top / 4) * 4;
            if (!rows.has(key)) rows.set(key, []);
            rows.get(key).push({ card: c, rect: r, box: c.querySelector('.lt-ava-box').getBoundingClientRect() });
          }
          const sortedRowKeys = [...rows.keys()].sort((a, b) => a - b);
          let minBoxH = Infinity;
          for (const b of boxes) minBoxH = Math.min(minBoxH, b.height);
          let noRowOverlap = true;
          for (let i = 1; i < sortedRowKeys.length; i++) {
            const prevBottom = Math.max(...rows.get(sortedRowKeys[i - 1]).map(x => x.rect.bottom));
            const curTop = Math.min(...rows.get(sortedRowKeys[i]).map(x => x.rect.top));
            if (curTop < prevBottom - 0.5) noRowOverlap = false;
          }
          let allBadgesInside = true;
          for (const c of cards) {
            const b = c.querySelector('.lt-ava-box').getBoundingClientRect();
            const badge = c.querySelector('.lt-ava-ord, .lt-ava-price');
            if (badge) {
              const br = badge.getBoundingClientRect();
              if (br.left < b.left - 0.5 || br.right > b.right + 0.5 || br.top < b.top - 0.5 || br.bottom > b.bottom + 0.5) {
                allBadgesInside = false;
              }
            }
          }
          return { minBoxH, noRowOverlap, allBadgesInside, scrollable: grid.scrollHeight > grid.clientHeight + 20 };
        };
        const top = checkState();
        grid.scrollTop = Math.floor((grid.scrollHeight - grid.clientHeight) / 2);
        const mid = checkState();
        grid.scrollTop = grid.scrollHeight;
        const bot = checkState();
        lolToolsState.champions = origChamps;
        lolToolsState.priority = origPrio;
        renderLolCandidates({ resetCandScroll: true });
        return { top, mid, bot };
      });
      for (const pos of ['top', 'mid', 'bot']) {
        const m = scrollMetrics[pos];
        assert.equal(m.scrollable, true, `120-champ grid must scroll at ${vp.width}x${vp.height}`);
        assert.ok(m.minBoxH >= 52, `Avatar box squashed to ${m.minBoxH}px at ${vp.width}x${vp.height} (${pos})`);
        assert.equal(m.noRowOverlap, true, `Rows overlapped at ${vp.width}x${vp.height} (${pos})`);
        assert.equal(m.allBadgesInside, true, `Badge escaped .lt-ava-box at ${vp.width}x${vp.height} (${pos})`);
      }
    }
    await page.setViewportSize({ width: 480, height: 660 });
    // 输入法合成态 isComposing: true 按 Escape 绝不关闭抽屉
    await page.evaluate(() => {
      const ev = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true });
      Object.defineProperty(ev, 'isComposing', { value: true });
      document.dispatchEvent(ev);
    });
    assert.equal(await page.locator('#ltPickerDrawer').isVisible(), true);
    await page.keyboard.press('Escape');
    assert.equal(await page.locator('#ltPickerDrawer').isHidden(), true);

    // 拖拽 + window.blur 防残留；并发刷新保护 ltSaveDirty
    const dragOk = await page.evaluate(() => {
      const firstRow = document.querySelector('#ltPriorityList .lt-prio-item');
      const r = firstRow.getBoundingClientRect();
      firstRow.dispatchEvent(new PointerEvent('pointerdown', { button: 0, clientX: r.left + 20, clientY: r.top + 10, bubbles: true }));
      document.dispatchEvent(new PointerEvent('pointermove', { clientX: r.left + 20, clientY: r.top + 38, bubbles: true }));
      const started = !!document.querySelector('.lt-drag-pill') && document.body.classList.contains('lt-prio-dragging');
      window.dispatchEvent(new Event('blur'));
      const cleaned = !document.querySelector('.lt-drag-pill') && !document.body.classList.contains('lt-prio-dragging');
      return { started, cleaned };
    });
    assert.deepEqual(dragOk, { started: true, cleaned: true });

    // 两步内联清空确认
    const countBeforeClear = await page.evaluate(() => lolToolsState.priority.length);
    await page.locator('#ltClearPriority').click();
    assert.equal(await page.locator('#ltClearPriority').textContent(), '确认清空?');
    assert.equal(await page.evaluate(() => lolToolsState.priority.length), countBeforeClear);
    await page.locator('#ltClearPriority').click();
    assert.equal(await page.evaluate(() => lolToolsState.priority.length), 0);
    // 恢复优先队列并测试单击立即执行、运行中余额实时跳动、主页运行中指示、停止钮防回弹、双 toast 去重、结果回执卡、异常清理与前台唤醒同步
    await page.evaluate(() => { lolToolsState.priority = [157, 103]; renderLolPriorityList(); });
    await page.evaluate(() => { window.backupFixture.holdLolTask = true; window.backupFixture.lolTaskFailed = true; });
    await page.locator('#ltBuyBtn').click();
    await page.waitForFunction(() => typeof window.backupFixture.releaseLolTask === 'function');
    // 推送限流退避实时战报，并验证顶栏蓝精萃实时跳动到 200
    await page.evaluate(() => {
      const f = window.backupFixture;
      f.emit('lol-tools-progress', {
        task: 'buy_champions', run_id: f.activeLolRunId, running: true, finished: false,
        done: 1, total: 2, succeeded: 1, failed: 0, skipped: 0,
        phase: 'waiting_retry', stopping: false, current_item: '阿狸', remaining_essence: 200, retry_in_secs: 2,
        message: '商店限流，2s 后重试阿狸'
      });
    });
    assert.equal(await page.locator('#ltProgressPhase').textContent(), '限流退避');
    assert.match(await page.locator('#ltProgressCur').textContent(), /阿狸.*2s/);
    assert.equal(await page.locator('#ltBeVal').textContent(), '200', 'Topbar blue essence must update live during task progress');
    // 运行中策略与队列锁定
    assert.equal(await page.locator('#ltOpenPicker').isDisabled(), true);
    assert.equal(await page.locator('#ltFillCheapest').getAttribute('aria-disabled'), 'true');
    // 切回 LOL 主页验证 #openLolTools 运行中徽标
    await page.locator('#closeLolTools').click();
    await page.waitForFunction(() => document.querySelector('#page-lol').classList.contains('show'));
    assert.equal(await page.locator('#openLolTools').evaluate(n => n.classList.contains('is-running')), true);
    assert.equal(await page.locator('#openLolToolsLabel').textContent(), '运行中');
    await page.locator('#openLolTools').click();
    await page.waitForFunction(() => document.querySelector('#page-lol-tools').classList.contains('show'));
    // 点击停止，后续进度事件绝不解锁停止钮
    await page.locator('#ltStopBtn').click();
    assert.equal(await page.locator('#ltStopBtn').isDisabled(), true);
    await page.evaluate(() => {
      const f = window.backupFixture;
      f.emit('lol-tools-progress', {
        task: 'buy_champions', run_id: f.activeLolRunId, running: true, finished: false,
        done: 1, total: 2, succeeded: 1, failed: 0, skipped: 0,
        phase: 'buying', stopping: false, current_item: '阿狸', message: '继续购买中'
      });
    });
    assert.equal(await page.locator('#ltStopBtn').isDisabled(), true, 'Stopping button must stay locked across subsequent progress events');
    assert.equal(await page.locator('#ltStopBtn').textContent(), '正在停止…');
    // 结束任务：校验按 run_id 去重只弹 1 次 toast、1 次立即刷新，且结果回执卡含可展开失败明细与手动关闭
    const dedupCheck = await page.evaluate(async () => {
      const f = window.backupFixture;
      const snapBefore = f.calls.filter(c => c.command === 'lol_tools_snapshot').length;
      let finishToasts = 0;
      const origToast = toast;
      toast = (m, ...rest) => { if(String(m).includes('完成 1 项')) finishToasts++; return origToast(m, ...rest); };
      f.holdLolTask = false;
      f.releaseLolTask();
      delete f.releaseLolTask;
      await new Promise(r => setTimeout(r, 80));
      toast = origToast;
      const snapAfter = f.calls.filter(c => c.command === 'lol_tools_snapshot').length;
      return { finishToasts, snapDelta: snapAfter - snapBefore };
    });
    assert.deepEqual(dedupCheck, { finishToasts: 1, snapDelta: 1 }, 'Finished event + IPC return with same run_id must deduplicate toast & immediate refresh');
    assert.equal(await page.locator('#ltProgressFailures').isVisible(), true);
    assert.match(await page.locator('#ltFailureList').textContent(), /阿狸：商店暂时繁忙/);
    await page.locator('#ltDismissResultBtn').click();
    assert.equal(await page.locator('#ltProgressBox').isHidden(), true);
    // 任务异常：单击直接启动，不再卡死 10% 进度条，转为可关闭错误回执卡
    await page.evaluate(() => { window.backupFixture.lolTaskFailed = false; window.backupFixture.failLolTask = true; });
    await page.locator('#ltBuyBtn').click();
    await page.waitForFunction(() => document.querySelector('#ltProgressBox').dataset.status === 'error');
    assert.equal(await page.locator('#ltStopBtn').isHidden(), true);
    assert.equal(await page.locator('#ltDismissResultBtn').isVisible(), true);
    assert.equal(await page.locator('#ltProgressFill').evaluate(n => n.style.width), '0%');
    await page.locator('#ltDismissResultBtn').click();
    await page.evaluate(() => { window.backupFixture.failLolTask = false; });
    // 窗口重新聚焦自动触发静默同步
    const focusSnap = await page.evaluate(async () => {
      const f = window.backupFixture;
      const before = f.calls.filter(c => c.command === 'lol_tools_snapshot').length;
      window.dispatchEvent(new Event('focus'));
      await new Promise(r => setTimeout(r, 80));
      return f.calls.filter(c => c.command === 'lol_tools_snapshot').length - before;
    });
    assert.ok(focusSnap >= 1, 'Window focus while on lol-tools must trigger silent snapshot refresh');
    console.log('PASS LOL tools full flow: instant actions, live essence sync, no confirm/refresh chrome, avatar-grid dynamic picker, dedup, stop lock, receipt card & error cleanup');

    // 3b. 持久化专项：启动未加载锁定不覆写空队列 + 本地配置秒恢复顺序 + 飞行期刷新等待 + 关闭窗口前强制 flush
    const persistPage = await browser.newPage({ viewport: { width: 480, height: 660 } });
    persistPage.setDefaultTimeout(10000);
    persistPage.on('pageerror', error => errors.push(error.message));
    await persistPage.addInitScript(() => {
      const listeners = {};
      const clone = v => structuredClone(v);
      const saved = {
        priority_champions: [103, 777, 157],
        fill_cheapest_after_priority: true,
        stop_on_unaffordable_priority: false,
        champions: [
          { id: 103, name: '九尾妖狐 阿狸', tags: ['mage'], be_price: 3150, original_price: 3150, owned: false },
          { id: 777, name: '封魔剑魂 永恩', tags: ['assassin'], be_price: 3150, original_price: 3150, owned: false },
          { id: 157, name: '疾风剑豪 亚索', tags: ['fighter'], be_price: 1575, original_price: 1575, owned: false },
        ],
      };
      window.persistFixture = {
        saved,
        calls: [],
        holdConfig: true,
        holdSnapshot: true,
        holdSave: false,
      };
      window.__TAURI__ = {
        event: { listen: async (n, fn) => { (listeners[n] ||= []).push(fn); return () => {}; } },
        dialog: { open: async () => null },
        window: { getCurrentWindow: () => ({ onCloseRequested: async () => {}, minimize() {}, hide() {}, close() {} }) },
        core: {
          invoke: async (command, args = {}) => {
            const f = window.persistFixture;
            f.calls.push({ command, args: clone(args) });
            if(command === 'get_status') return { lol_root: 'D:\\LOL', steam_root: 'D:\\Steam', paths_valid: { lol: true, steam: true }, steam_running: false, lol_client_running: false, lol_guard_on: false, steam_operation: null };
            if(command === 'get_settings') return { accent: '#5E8BFF', close_behavior: 'tray', autostart: false, start_minimized: false };
            if(command === 'accounts_list' || command === 'lol_accounts_list' || command === 'list_logs') return [];
            if(command === 'update_status') return { current_version: '0.1.29', latest_version: null, available: false, status: 'idle', message: '', downloaded_path: null };
            if(command === 'backup_get' || command === 'lol_backup_get') return { state_version: 1, config: { enabled: false }, config_verified: false, status: 'idle', queue: [], missing_password_accounts: [], unconfirmed_password_accounts: [] };
            if(command === 'shared_backup_get') return { state_version: 1, connection: { host: '', port: 22, username: '', password: '', fingerprint: '' }, games: { steam: { enabled: false }, lol: { enabled: false } } };
            if(command === 'lol_tools_get_config') {
              if(f.holdConfig) await new Promise(r => f.releaseConfig = r);
              return {
                priority_champions: clone(f.saved.priority_champions),
                fill_cheapest_after_priority: f.saved.fill_cheapest_after_priority,
                stop_on_unaffordable_priority: f.saved.stop_on_unaffordable_priority,
                champions_cache: clone(f.saved.champions.map(c => ({ id: c.id, name: c.name, tags: c.tags, be_price: c.be_price })))
              };
            }
            if(command === 'lol_tools_snapshot') {
              if(f.holdSnapshot) await new Promise(r => f.releaseSnapshot = r);
              return {
                client_connected: false,
                client_state: 'disconnected',
                client_error: '未检测到运行中的 LOL 客户端',
                blue_essence: null,
                orange_essence: null,
                champions: clone(f.saved.champions),
                priority_champions: clone(f.saved.priority_champions),
                fill_cheapest_after_priority: f.saved.fill_cheapest_after_priority,
                stop_on_unaffordable_priority: f.saved.stop_on_unaffordable_priority,
                be_loot_count: 0, be_capsule_count: 0, be_shard_count: 0, be_perm_count: 0, be_expected_essence: 0,
                oe_loot_count: 0, oe_skin_shard_count: 0, oe_statstone_count: 0, oe_other_count: 0, oe_expected_essence: 0, oe_expected_essence_no_statstones: 0,
                running_task: null
              };
            }
            if(command === 'lol_tools_save_config') {
              if(f.holdSave) await new Promise(r => f.releaseSave = r);
              f.saved.priority_champions = clone(args.priorityChampions || []);
              f.saved.fill_cheapest_after_priority = !!args.fillCheapestAfterPriority;
              if(args.stopOnUnaffordablePriority !== undefined) f.saved.stop_on_unaffordable_priority = !!args.stopOnUnaffordablePriority;
              return null;
            }
            return null;
          }
        }
      };
    });
    await persistPage.goto(pathToFileURL(path.resolve(__dirname, '../assets/index.html')).href);
    await persistPage.locator('#openLolTools').click();
    await persistPage.waitForFunction(() => document.querySelector('#page-lol-tools').classList.contains('show'));
    // A. 配置尚未加载完成前锁定编辑，点击策略开关不得将空队列覆写进后端
    assert.equal(await persistPage.locator('#ltOpenPicker').isDisabled(), true);
    assert.equal(await persistPage.locator('#ltFillCheapest').getAttribute('aria-disabled'), 'true');
    await persistPage.locator('#ltFillCheapest').click({ force: true });
    assert.equal(await persistPage.evaluate(() => window.persistFixture.calls.filter(c => c.command === 'lol_tools_save_config').length), 0);
    // B. 即使 LCU 快照仍在挂起，仅凭 lol_tools_get_config 即刻恢复精确顺序 [103, 777, 157] 与缓存英雄名称
    await persistPage.evaluate(() => { const f = window.persistFixture; f.holdConfig = false; f.releaseConfig(); delete f.releaseConfig; });
    await persistPage.waitForFunction(() => lolToolsState.configLoaded === true);
    assert.deepEqual(await persistPage.evaluate(() => [...lolToolsState.priority]), [103, 777, 157]);
    assert.deepEqual(
      await persistPage.locator('#ltPriorityList .lt-prio-item').evaluateAll(els => els.map(el => Number(el.dataset.id))),
      [103, 777, 157]
    );
    await persistPage.evaluate(() => { const f = window.persistFixture; f.holdSnapshot = false; f.releaseSnapshot(); delete f.releaseSnapshot; });
    await persistPage.waitForFunction(() => !lolToolsState.loading);
    // C. 在途保存尚未返回时触发 refreshLolTools()，必须先等待保存完成后再请求 snapshot
    await persistPage.evaluate(() => { window.persistFixture.holdSave = true; });
    await persistPage.locator('#ltPriorityList .lt-prio-item[data-id="157"] button[data-act="top"]').click();
    assert.deepEqual(await persistPage.evaluate(() => [...lolToolsState.priority]), [157, 103, 777]);
    const refreshAfterSave = await persistPage.evaluate(async () => {
      const f = window.persistFixture;
      const startCallLen = f.calls.length;
      const rPromise = refreshLolTools();
      await new Promise(r => setTimeout(r, 70));
      const snapIssuedBeforeSaveDone = f.calls.slice(startCallLen).some(c => c.command === 'lol_tools_snapshot');
      f.holdSave = false;
      f.releaseSave();
      delete f.releaseSave;
      await rPromise;
      return { snapIssuedBeforeSaveDone, orderAfterRefresh: [...lolToolsState.priority], savedOrder: [...f.saved.priority_champions] };
    });
    assert.deepEqual(refreshAfterSave, {
      snapIssuedBeforeSaveDone: false,
      orderAfterRefresh: [157, 103, 777],
      savedOrder: [157, 103, 777]
    });
    // D. 调序后防抖未落地时立刻点 #btnClose，必须强制 flush 落盘最新顺序
    await persistPage.locator('#ltPriorityList .lt-prio-item[data-id="777"] button[data-act="top"]').click();
    await persistPage.locator('#btnClose').click();
    await persistPage.waitForFunction(() => JSON.stringify(window.persistFixture.saved.priority_champions) === '[777,157,103]');
    await persistPage.close();
    console.log('PASS LOL priority persistence: pre-load lock, instant recovery, inflight save barrier & flush-on-close');

    // 4. 路径模态 #pathMask 无障碍、去 1.4s 延迟与并发保护
    await page.locator('#closeLolTools').click();
    await page.waitForFunction(() => document.querySelector('#page-lol').classList.contains('show'));
    await page.locator('#page-lol .pathbar .mini-link').click();
    await page.locator('#pathMask').waitFor({ state: 'visible' });
    assert.equal(await page.locator('#closePath').evaluate(n => n.tagName), 'BUTTON');
    await page.locator('#mLolPath').fill('D:\\invalid_lol_dir');
    await page.evaluate(() => { window.backupFixture.holdSetPaths = true; });
    const tPathStart = Date.now();
    await page.locator('#reDetectPath').click();
    await page.waitForFunction(() => typeof window.backupFixture.releaseSetPaths === 'function');
    assert.equal(await page.locator('#savePath').isDisabled(), true, 'Concurrent save must be blocked during path validation');
    assert.equal(await page.locator('#mLolPath').isDisabled(), true);
    await page.evaluate(() => { const f = window.backupFixture; f.holdSetPaths = false; f.releaseSetPaths(); delete f.releaseSetPaths; });
    await page.waitForFunction(() => !pathBusy);
    assert.ok(Date.now() - tPathStart < 1000, 'Artificial 1.4s path validation delay must be removed');
    assert.equal(await page.locator('#mLolPath').evaluate(n => n.classList.contains('err')), true);
    // Tab 焦点陷阱 + Escape 关闭
    await page.locator('#savePath').focus();
    await page.keyboard.press('Tab');
    assert.equal(await page.locator('#closePath').evaluate(n => n === document.activeElement), true);
    await page.keyboard.press('Escape');
    assert.equal(await page.locator('#pathMask').isVisible(), false);
    console.log('PASS path modal accessibility, Tab trap, Escape close, instant validation and concurrency lock');

    // 5. 设置页：启动最小化真实开关 #tgStartMinimized、失败回滚 UI 与 4 款强调色切换
    await page.locator('#nav-settings').click();
    await page.waitForFunction(() => document.querySelector('#page-settings').classList.contains('show'));
    assert.equal(await page.locator('#tgStartMinimized').count(), 1);
    await page.locator('#tgStartMinimized').click();
    await page.evaluate(() => flushSettings());
    assert.equal(await page.evaluate(() => window.backupFixture.settings.start_minimized), true);
    // 失败回滚 UI
    await page.evaluate(() => { window.backupFixture.failSettings = true; });
    await page.locator('#tgAutostart').click();
    await page.evaluate(() => flushSettings());
    assert.equal(await page.locator('#tgAutostart').evaluate(n => n.classList.contains('on')), false, 'Failed set_settings must roll back toggle UI');
    await page.evaluate(() => { window.backupFixture.failSettings = false; });
    // 强调色切换
    await page.locator('#swatches .sw[data-c="#38A8B8"]').click();
    assert.equal(await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue('--acc').trim().toLowerCase()), '#38a8b8');
    console.log('PASS settings: start_minimized toggle, failure rollback and accent swatches');

    // 6. 日志页：仅看失败筛选 + 关键词搜索 + 点击复制失败详情
    await page.evaluate(() => {
      const f = window.backupFixture;
      f.logs = [
        { kind: 'lol', ts_ms: Date.now(), title: '自动买英雄失败', detail: 'HTTP 429 商店限流', ok: false },
        { kind: 'steam', ts_ms: Date.now() - 1000, title: '配置覆盖成功', detail: '已写入 3 个文件', ok: true }
      ];
      state.logsDirty = true;
    });
    await page.locator('#nav-logs').click();
    await page.waitForFunction(() => document.querySelectorAll('#list .entry').length === 2);
    await page.locator('#logOnlyFail').click();
    assert.equal(await page.locator('#list .entry').count(), 1);
    await page.locator('#logSearch').fill('429');
    assert.equal(await page.locator('#list .entry').count(), 1);
    await page.locator('#list .entry .e-desc').click();
    await page.waitForFunction(() => window.backupFixture.copied.includes('HTTP 429 商店限流'));
    await page.locator('#logSearchClear').click();
    await page.locator('#logOnlyFail').click();
    await page.evaluate(() => { window.backupFixture.logs = []; state.logsDirty = true; });
    console.log('PASS logs page: only-fail filter, keyword search and click-to-copy error detail');

    // 7. Ticker resize 不复活 .fade、不破坏 sticky
    await page.evaluate(() => {
      toast('已渐隐旧消息', 'ok', false);
      document.querySelector('#ticker').classList.add('fade');
      window.dispatchEvent(new Event('resize'));
    });
    assert.equal(await page.locator('#ticker').evaluate(n => n.classList.contains('fade')), true, 'Resize must not resurrect faded toast');
    await page.evaluate(() => {
      toast('进行中的常驻消息', null, true);
      window.dispatchEvent(new Event('resize'));
    });
    assert.equal(await page.evaluate(() => toastTimer), null, 'Resize must preserve sticky toast without scheduling fade');
    console.log('PASS ticker resize preserves fade and sticky states');

    // 8. Steam 覆盖进度环 --p 阶段推进 + coverBadgeFail 定时器防竞态 + 5 模态全禁用 Tab 不报错
    await page.locator('#nav-steam').click();
    await page.waitForFunction(() => document.querySelector('#page-steam').classList.contains('show'));
    await page.evaluate(async () => {
      const f = window.backupFixture;
      f.status = { ...f.status, steam_running: true, current_steam_id64: '76561198000000001' };
      await refreshStatus();
    });
    await page.evaluate(() => coverBadgeFail());
    await page.locator('#coverBtn').click();
    await page.waitForFunction(() => typeof window.backupFixture.releaseCover === 'function');
    await page.evaluate(() => {
      const f = window.backupFixture;
      f.emit('steam-operation', { generation: ++f.generation, phase: 'stopping', message: '停止 Steam', sid64: f.status.current_steam_id64 });
    });
    assert.equal(await page.locator('#coverBtn').evaluate(el => el.style.getPropertyValue('--p')), '25');
    await page.evaluate(() => {
      const f = window.backupFixture;
      f.emit('steam-operation', { generation: ++f.generation, phase: 'starting', message: '重启 Steam', sid64: f.status.current_steam_id64 });
    });
    assert.equal(await page.locator('#coverBtn').evaluate(el => el.style.getPropertyValue('--p')), '90');
    await page.evaluate(() => window.backupFixture.releaseCover());
    await page.waitForFunction(() => document.querySelector('#coverBadge').textContent === '完成');
    assert.equal(await page.locator('#coverBtn').evaluate(el => el.style.getPropertyValue('--p')), '100');

    // 备份弹窗全按钮禁用时按 Tab 不抛 TypeError
    await page.locator('#openBackup').click();
    await page.evaluate(() => {
      document.querySelectorAll('#backupMask button, #backupMask input').forEach(n => { n.dataset.prevDis = n.disabled ? '1' : ''; n.disabled = true; });
    });
    await page.keyboard.press('Tab');
    await page.evaluate(() => {
      document.querySelectorAll('#backupMask button, #backupMask input').forEach(n => { n.disabled = n.dataset.prevDis === '1'; delete n.dataset.prevDis; });
    });
    await page.keyboard.press('Escape');
    assert.equal(await page.locator('#backupMask').isVisible(), false);
    console.log('PASS Steam cover progress ring phases, fail timer safety and all-disabled modal Tab trap');

    // 9. 关于页长文案下顶部 .hero 不被向上裁切
    await page.locator('#nav-about').click();
    await page.waitForFunction(() => document.querySelector('#page-about').classList.contains('show'));
    await page.evaluate(() => {
      document.querySelector('#updateStatus').textContent = '已保存至 D:\\Very\\Long\\Nested\\Path\\GameReady\\Data\\updates\\GameReady-0.1.99-windows-x64.exe。'.repeat(5);
      document.querySelector('#page-about').scrollTop = 0;
    });
    const aboutHeroVisible = await page.evaluate(() => {
      const p = document.querySelector('#page-about').getBoundingClientRect();
      const h = document.querySelector('#page-about .hero').getBoundingClientRect();
      return h.top >= p.top - 1;
    });
    assert.equal(aboutHeroVisible, true, 'About page hero must never clip above the top edge');
    console.log('PASS about page hero never clips above top edge on overflow');

    // 10. v0.1.32 综合回归断言：侧栏拖拽、识别色系、便携号去重、IME 屏蔽、覆盖徽标回落、设置并发回滚保护、日志键盘复制/折叠、LOL 全拼/断连/迟到事件/停止恢复
    await page.locator('#nav-steam').click();
    await page.waitForFunction(() => document.querySelector('#page-steam').classList.contains('show'));
    // 10.1 Steam 识别按钮使用 .steam-soft（不串 .primary）
    await page.evaluate(() => {
      steamOperation = null;
      window.backupFixture.operation = null;
      clipboardCredentials = { account: 'fixture_u', password: 'fixture_p' };
      updateRecognitionButton();
    });
    assert.equal(await page.locator('#recognizeLogin').evaluate(n => n.classList.contains('steam-soft') && !n.classList.contains('primary')), true, 'Steam recognize button must use .steam-soft');
    await page.evaluate(() => { clipboardCredentials = null; updateRecognitionButton(); });
    // 10.2 LOL 识别按钮使用 .lol-soft（不串 .primary）
    await page.locator('#nav-lol').click();
    await page.waitForFunction(() => document.querySelector('#page-lol').classList.contains('show'));
    await page.evaluate(() => {
      lolClipboardCredentials = { account: '123456', password: 'fixture_p' };
      updateLolRecognitionButton();
    });
    assert.equal(await page.locator('#recognizeLolAccount').evaluate(n => n.classList.contains('lol-soft') && !n.classList.contains('primary')), true, 'LOL recognize button must use .lol-soft');
    await page.evaluate(() => { lolClipboardCredentials = null; updateLolRecognitionButton(); });

    // 10.3 Steam 无昵称便携号不重复渲染括号 .an，且 IME Enter 不触发登录提交
    await page.locator('#nav-steam').click();
    await page.waitForFunction(() => document.querySelector('#page-steam').classList.contains('show'));
    await page.evaluate(() => {
      state.accounts = [
        { account_name: 'plain_acc', persona_name: '', steam_id64: '76561198000000101', timestamp: 1700000000 },
        { account_name: 'same_acc', persona_name: 'same_acc', steam_id64: '76561198000000102', timestamp: 1700000001 },
        { account_name: 'nick_acc', persona_name: 'Display', steam_id64: '76561198000000103', timestamp: 1700000002 }
      ];
      renderAccountsPage();
    });
    assert.equal(await page.locator('#acctCards .acct[data-account="plain_acc"] .an').count(), 0, 'Empty persona_name must not render duplicate (.an)');
    assert.equal(await page.locator('#acctCards .acct[data-account="same_acc"] .an').count(), 0, 'Same persona_name must not render duplicate (.an)');
    assert.equal(await page.locator('#acctCards .acct[data-account="nick_acc"] .an').count(), 1, 'Distinct persona_name must keep (.an)');
    const loginCallsBeforeIme = await page.evaluate(() => window.backupFixture.calls.filter(c => c.command === 'login_new').length);
    await page.locator('#fUser').fill('ime_user');
    await page.locator('#fPass').fill('ime_pass');
    await page.evaluate(() => {
      document.querySelector('#fPass').dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', isComposing: true, bubbles: true }));
    });
    assert.equal(await page.evaluate(() => window.backupFixture.calls.filter(c => c.command === 'login_new').length), loginCallsBeforeIme, 'IME composing Enter must not submit Steam login');
    await page.locator('#fUser').fill('');
    await page.locator('#fPass').fill('');

    // 10.4 覆盖完成后 3s 徽标自动回落「就绪中」
    await page.evaluate(async () => {
      const f = window.backupFixture;
      f.status = { ...f.status, steam_running: true, current_steam_id64: '76561198000000001' };
      await refreshStatus();
      coverBadgeTimer = null;
    });
    await page.locator('#coverBtn').click();
    await page.waitForFunction(() => typeof window.backupFixture.releaseCover === 'function');
    await page.evaluate(() => window.backupFixture.releaseCover());
    await page.waitForFunction(() => document.querySelector('#coverBadge').textContent === '完成');
    assert.equal(await page.evaluate(() => coverBadgeTimer !== null), true, 'Cover success must schedule 3s badge reset timer');
    await page.waitForFunction(() => document.querySelector('#coverBadge').textContent === '就绪中', { timeout: 5000 });

    // 10.5 设置页并发改动时，旧 set_settings 失败不得回滚覆盖新值
    await page.locator('#nav-settings').click();
    await page.waitForFunction(() => document.querySelector('#page-settings').classList.contains('show'));
    await page.evaluate(async () => {
      const f = window.backupFixture;
      state.settings.autostart = false;
      lastSavedSettings = structuredClone(state.settings);
      applySettings(state.settings, false);
      f.holdSettings = true;
      f.failSettings = true;
      // 触发第一次保存并悬停在 await
      state.settings.autostart = true;
      $('tgAutostart').classList.add('on');
      const p = flushSettings();
      // 并发修改第二项设置（挂起新防抖定时器）
      state.settings.start_minimized = !state.settings.start_minimized;
      $('tgStartMinimized').classList.toggle('on', state.settings.start_minimized);
      queueSaveSettings();
      await new Promise(r => setTimeout(r, 20));
      f.holdSettings = false;
      if (f.releaseSettings) f.releaseSettings();
      await p;
      f.failSettings = false;
    });
    assert.equal(await page.locator('#tgAutostart').evaluate(n => n.classList.contains('on')), true, 'Stale set_settings failure must not roll back newer concurrent draft');
    await page.evaluate(async () => {
      if (settingsTimer) { clearTimeout(settingsTimer); settingsTimer = null; }
      state.settings.autostart = false;
      state.settings.start_minimized = false;
      await flushSettings();
      applySettings(state.settings, false);
    });

    // 10.6 日志页长详情折叠/展开不误触发复制，且键盘 Enter 可复制
    await page.evaluate(() => {
      const f = window.backupFixture;
      f.copied = '';
      f.logs = [
        { kind: 'lol', ts_ms: Date.now(), title: '超长日志测试', detail: 'A'.repeat(200), ok: false }
      ];
      state.logsDirty = true;
    });
    await page.locator('#nav-logs').click();
    await page.waitForFunction(() => document.querySelectorAll('#list .entry').length === 1);
    assert.equal(await page.locator('#list .entry .e-desc-text.clamped').count(), 1, 'Long log detail must start clamped');
    assert.equal(await page.locator('#list .entry .e-expand-btn').textContent(), '展开');
    await page.locator('#list .entry .e-expand-btn').click();
    assert.equal(await page.locator('#list .entry .e-desc-text.clamped').count(), 0, 'Clicking expand must unclamp text');
    assert.equal(await page.locator('#list .entry .e-expand-btn').textContent(), '收起');
    assert.equal(await page.evaluate(() => window.backupFixture.copied), '', 'Clicking expand button must not copy');
    await page.locator('#list .entry .e-desc').focus();
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => window.backupFixture.copied.includes('A'.repeat(50)));
    await page.evaluate(() => { window.backupFixture.logs = []; state.logsDirty = true; });

    // 10.7 侧栏长按拖拽后不吞下一次点击（eatClick 异步复位）
    await page.evaluate(() => {
      const steamNav = document.querySelector('#nav-steam');
      const r = steamNav.getBoundingClientRect();
      steamNav.dispatchEvent(new PointerEvent('pointerdown', { button: 0, clientX: r.left + 10, clientY: r.top + 10, bubbles: true }));
    });
    await page.waitForTimeout(440);
    await page.evaluate(() => {
      window.dispatchEvent(new PointerEvent('pointerup', { bubbles: true }));
    });
    await page.waitForTimeout(30);
    await page.locator('#nav-about').click();
    await page.waitForFunction(() => document.querySelector('#page-about').classList.contains('show'));
    // 恢复默认顺序避免影响后续测试
    await page.evaluate(() => localStorage.removeItem('gr_nav_order'));

    // 10.8 LOL 自动化工具：全拼补字、离线→在线递增 ltIconEpoch、断连清 clientRunning、迟到 running:true 过滤、停止保留进度且抛错可恢复
    await page.evaluate(async () => {
      const f = window.backupFixture;
      f.lolTools.champions = [
        { id: 126, name: '未来守护者 杰斯', tags: ['Fighter', 'Marksman'], be_price: 2400, owned: false },
        { id: 39, name: '刀锋舞者 艾瑞莉娅', tags: ['Fighter', 'Assassin'], be_price: 2400, owned: false },
        { id: 62, name: '齐天大圣 孙悟空', tags: ['Fighter', 'Tank'], be_price: 2400, owned: false }
      ];
      f.lolTools.client_connected = false;
      f.lolTools.client_state = 'disconnected';
      await openLolTools();
    });
    assert.equal(await page.evaluate(() => matchChampFuzzy(lolToolsState.champions.find(c => c.id === 126), 'jiesi')), true, 'LT_PY_MAP must match jiesi');
    assert.equal(await page.evaluate(() => matchChampFuzzy(lolToolsState.champions.find(c => c.id === 39), 'airuiliya')), true, 'LT_PY_MAP must match airuiliya');
    assert.equal(await page.evaluate(() => matchChampFuzzy(lolToolsState.champions.find(c => c.id === 62), 'sunwukong')), true, 'LT_PY_MAP must match sunwukong');
    const epochBefore = await page.evaluate(() => ltIconEpoch);
    await page.evaluate(async () => {
      const f = window.backupFixture;
      f.lolTools.client_connected = true;
      f.lolTools.client_state = 'ready';
      f.lolTools.blue_essence = 5000;
      await refreshLolTools({ silent: true });
    });
    assert.equal(await page.evaluate(() => ltIconEpoch) > epochBefore, true, 'Offline->ready transition must bump ltIconEpoch');
    await page.evaluate(async () => {
      const f = window.backupFixture;
      f.lolTools.client_connected = false;
      f.lolTools.client_state = 'disconnected';
      await refreshLolTools({ silent: true });
    });
    assert.equal(await page.evaluate(() => lolToolsState.clientRunning), false, 'Disconnected snapshot must reset clientRunning');
    // 迟到的已结束 run_id running:true 事件不锁死 UI
    await page.evaluate(() => {
      applyLolToolsProgress({ run_id: 9999, running: false, finished: true, done: 1, total: 1, succeeded: 1, failed: 0, message: '完成' });
      applyLolToolsProgress({ run_id: 9999, running: true, done: 0, total: 1, phase: 'buying', message: '迟到旧事件' });
    });
    assert.equal(await page.evaluate(() => lolToolsState.running), false, 'Late running:true for finished run_id must be ignored');
    // 点击停止保留进度，且 lol_tools_stop 抛错可恢复
    await page.evaluate(() => {
      window.backupFixture.failLolStop = true;
      applyLolToolsProgress({ run_id: 10001, running: true, done: 3, total: 10, phase: 'buying', message: '正在购买第 4 位' });
    });
    await page.locator('#ltStopBtn').click();
    await page.waitForFunction(() => !lolToolsState.stopping);
    assert.equal(await page.locator('#ltProgressCount').textContent(), '3/10', 'Stop button must preserve progress count');
    assert.equal(await page.locator('#ltStopBtn').isDisabled(), false, 'Failed stop IPC must re-enable stop button');
    await page.evaluate(() => {
      window.backupFixture.failLolStop = false;
      applyLolToolsProgress({ run_id: 10001, running: false, finished: true, cancelled: true, done: 3, total: 10, succeeded: 3, failed: 0, message: '已停止' });
    });
    // v0.1.33：1~3 条失败原因自动展开，>3 条默认折叠
    await page.evaluate(() => {
      applyLolToolsProgress({
        run_id: 10002, running: false, finished: true, done: 1, total: 1, succeeded: 0, failed: 1,
        message: '分解失败：共 1 件未能分解',
        failure_reasons: ['封魔剑魂：客户端拒绝了此次战利品操作']
      });
    });
    assert.equal(await page.locator('#ltProgressFailures').evaluate(n => n.open), true, '1-3 failure reasons must auto-expand');
    await page.evaluate(() => {
      applyLolToolsProgress({
        run_id: 10003, running: false, finished: true, done: 4, total: 4, succeeded: 0, failed: 4,
        message: '分解失败：共 4 件未能分解',
        failure_reasons: ['A：失败', 'B：失败', 'C：失败', 'D：失败']
      });
    });
    assert.equal(await page.locator('#ltProgressFailures').evaluate(n => n.open), false, '>3 failure reasons must stay collapsed');
    console.log('PASS v0.1.32 regressions: rail drag eatClick, soft recognize tint, portable name dedup, IME guard, cover badge reset, concurrent settings rollback, log clamp/kbd copy, LOL pinyin/iconEpoch/disconnect/late-event/stop-recovery');

    await page.evaluate(()=>{
      const ids=[...document.querySelector('.rail').children].map(node=>node.id).filter(Boolean);
      localStorage.setItem('gr_nav_order',JSON.stringify(['nav-logs',...ids.filter(id=>id!=='nav-logs')]));
    });
    await page.reload();
    await page.waitForFunction(()=>document.querySelector('#page-logs').classList.contains('show'));
    await page.waitForFunction(()=>window.backupFixture.calls.some(call=>call.command==='list_logs'));
    assert.equal(await page.locator('#list .entry').count(),0);
    console.log('PASS folder-open failures remain visible and a saved Logs-first navigation starts without initialization errors');
    assert.deepEqual(errors, []);
    console.log('PASS no JavaScript runtime errors (480 x 660 viewport)');
  } finally {
    await browser.close();
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
