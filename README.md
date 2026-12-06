# GameReady

Windows 便携单文件游戏工具，支持 LOL 配置守护与自动化、Steam/LOL 账号管理及 SFTP 备份。

当前版本：**v0.1.27** · [下载 EXE](https://github.com/BigdataZjk/GameReady/releases/latest/download/gameready.exe) · [更新记录](https://github.com/BigdataZjk/GameReady/releases)

## 功能

- **英雄联盟**：配置守护（240 FPS）、账号管理与 WeGame 一键填入（内置 FakerInput 驱动）；客户端运行时支持按优先级自动用蓝精萃买英雄、战利品一键转蓝/橙精萃。
- **Steam**：一键覆盖设置，支持多账号切换、收藏与本机数据清理。
- **SFTP 备份**：支持 NAS 同步 Steam 与 LOL 账号。

## 使用与数据

1. 运行 `gameready.exe`，配置 LOL / Steam 目录即可。
2. 数据保存在同级 `Data`（本地明文存储，迁移时随夹复制，更新时保留）。

## 构建

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File build.ps1
```
