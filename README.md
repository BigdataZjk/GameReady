# GameReady

Windows 便携单文件游戏工具，采用 Obsidian Precision 界面，支持静默启动、LOL 配置守护与自动化、Steam/LOL 账号管理及 SFTP 备份。

当前版本：**v0.1.30** · [下载 EXE](https://github.com/BigdataZjk/GameReady/releases/latest/download/gameready.exe) · [更新记录](https://github.com/BigdataZjk/GameReady/releases)

## 功能

- **英雄联盟**：配置守护（240 FPS）、WeGame 一键填入（内置 FakerInput）；自动买英雄防限流与预算沙盘、战利品转蓝/转橙（含星碑保护）。
- **Steam**：一键覆盖设置，支持多账号切换、收藏与本机数据清理。
- **SFTP 备份**：支持 NAS 同步 Steam 与 LOL 账号。

## 使用与数据

1. 运行 `gameready.exe`，配置 LOL / Steam 目录即可。
2. 数据保存在同级 `Data`（本地明文存储，迁移时随夹复制，更新时保留）。

## 构建

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File build.ps1
```
