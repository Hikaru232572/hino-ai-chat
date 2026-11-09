# 补充的第三方许可原文

构建脚本优先使用依赖发布包自带的许可证。少数包没有携带全文，按 `upstream/index.json` 的精确版本从上游补充，原文保留在对应txt文件，文件首部记录来源。

- react-remove-scroll-bar：上游MIT文件；alloc-stdlib：发布提交对应BSD文件。
- Tauri插件及WebView2绑定：发布提交对应MIT文件；sys绑定与同提交的webview2-com共享上游许可证。
- eventsource-stream0.2.3的发布元数据为MIT OR Apache-2.0；此处选择Apache-2.0，附官方全文、作者及未修改源码地址。
- selectors0.38.0：附原始头部声明、未修改源码下载地址、Mozilla官方MPL2.0全文。

升级依赖时不自动沿用旧版本映射。若发布包缺少原文且没有精确版本补充，构建声明生成步骤失败，需要核查后补齐。生成结果随NSIS安装器分发；本目录是材料源，不是AAAAGENT源码复用。
