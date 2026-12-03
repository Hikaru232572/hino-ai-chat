# BaiShou Windows resources

Internal-test candidate only; see `tools/baishou-legal.txt` for unresolved license attribution and model-export rights.

Preparation requires the pinned backend checkout and its existing Windows dependency tree; `BAISHOU_BACKEND` overrides `D:/baishou-memory-backend`. Backend source is read only. From the repository root:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools/prepare-agent-sdk.ps1
node tools/prepare-baishou.mjs
node tools/third-party-notices.mjs
```

The prepare script rejects dirty tracked backend source, a different commit, Node or asset hashes. It copies the runtime dependency closure and support files to `src-tauri/resources/baishou/runtime`. The pinned source tar and license/notice files are placed under `src-tauri/resources/baishou/legal`. The installer license page includes the AGPL and explains where to find the archive after installation. The build sequence invokes these steps before bundling. To update pins, audit the inputs first, then run `node tools/prepare-baishou.mjs --write-lock` deliberately.

At runtime the application uses the bundled `resources/agent-sdk/node.exe` (v24.18.0), with `resources/baishou/runtime/dist/index.cjs`, `embed-server.cjs`, and `support/` scripts. The model accounts for 128.9 MiB of the approximately 688.5 MiB of uncompressed BaiShou resources. The application handles local process startup and data paths. Use `HINO_BAISHOU_LOG_LEVEL` to select `off`, `error`, `warn`, or `info` for supervised child diagnostics. `HINO_BAISHOU_START_TIMEOUT_SECS` sets the time allowed for each service to start and pass its readiness check. The default is 60 seconds per service.

A saved Settings value takes precedence over environment settings. For a fresh profile, `HINO_BAISHOU_MEMORY=0` disables both recall and writing, and `HINO_BAISHOU_MEMORY=1` enables both. When the global variable is unset, explicitly setting `HINO_BAISHOU_RECALL` or `HINO_BAISHOU_WRITE` enables only the options set to `1`. With all three variables unset, the current source enables both and starts the services on launch. Setting the switch off stops both services; existing memory is retained. An explicit deletion can still temporarily start the services to revoke existing memories.

Updating the application replaces installed resources and keeps `%LOCALAPPDATA%\hino-ai-chat`, including the chat database and the `baishou` subdirectory. The NSIS uninstaller retains that data by default. Its optional data-removal checkbox deletes the Hino user-data directories for the current Windows profile, including local memory, chat history and pending writes. The checkbox is ignored in update mode.

## Stage 6 files

- Release host, settings and replay: `src-tauri/src/baishou_host.rs`, `src-tauri/src/baishou_host/{commands,settings,process,auto_write,pending_writes}.rs`, and `src-tauri/src/{lib,chat,db}.rs`.
- Desktop settings: `src/components/{Settings,BaiShouSettings}.tsx`, `src/bridge.ts`, and `src/types.ts`.
- Installer resources: `.gitignore`, `src-tauri/{Cargo.toml,Cargo.lock,tauri.conf.json}`, `src-tauri/baishou-runtime/support/{backend-preload,embed-guard}.cjs`, and `tools/{prepare-agent-sdk.ps1,prepare-baishou.mjs,baishou.lock.json}`.
- Distribution notices: `tools/{third-party-notices.mjs,baishou-legal.txt,baishou-license-sources.json,baishou-packaging.md}`.
- Verification: `src-tauri/tests/{baishou_host,agent_memory_boundary}.rs` and `tools/{prepare-baishou.test.mjs,verify-baishou-runtime.cjs}`.
