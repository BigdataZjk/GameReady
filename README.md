# GameReady

Windows 便携单文件游戏工具，支持 LOL 配置守护与自动化、Steam/LOL 账号管理及 SFTP 备份。

当前版本：**v0.1.27** · [下载 EXE](https://github.com/BigdataZjk/GameReady/releases/latest/download/gameready.exe) · [更新记录](https://github.com/BigdataZjk/GameReady/releases)

## 核心功能

- **英雄联盟**：配置持续守护（默认 240 FPS）；账号管理与 WeGame 一键填入（内置 FakerInput 驱动）；客户端运行中支持按优先级自动用蓝精萃买英雄、战利品一键转蓝/橙精萃。
- **Steam**：一键覆盖全局与账号设置，支持多账号切换、新增、收藏及本地数据清理。
- **账号备份**：公共 SFTP（NAS）同步 Steam 与 LOL 账号，按游戏独立配置路径与自动备份。

## 使用与数据

1. 下载 `gameready.exe` 直接运行，配置 LOL / Steam 安装目录即可使用。
2. 设置、账号与日志保存在同级 `Data` 目录（本地明文存储，迁移时随目录复制，分享时勿附带）。
3. 更新直接替换 `gameready.exe` 并保留 `Data`。

## 源码构建

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File build.ps1
```
