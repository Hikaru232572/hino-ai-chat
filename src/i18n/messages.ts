import type { AppLocale } from "../state/locale";
import type { OrbAccessoryId } from "../state/orbAppearance";

export type MessageKey = keyof typeof ZH_MESSAGES;

const ZH_MESSAGES = {
  "session.personal": "Hino 个人记忆",
  "session.task": "任务会话 · 仅会话上下文",
  "plan.title": "计划",
  "plan.progress": "已完成 {done}/{total} 步",
  "plan.activeProgress": "{action}（{done}/{total}）",
  // Topbar
  "topbar.expandSidebar": "展开侧栏",
  "topbar.collapseSidebar": "收起侧栏",
  "topbar.selectSpace": "选择人物空间",
  "topbar.spaces": "人物空间",
  "topbar.primarySpace": "主空间",
  "topbar.editBot": "编辑当前人物",
  "topbar.newBot": "新建人物",
  "topbar.defaultWorkspace": "默认目录",
  "topbar.workspaceTitle": "当前执行目录：{dir}（点击修改）",
  "topbar.searchTitle": "全局命令与任务检索 (Ctrl+K)",
  "topbar.memory": "记忆",
  "topbar.memoryTitle": "打开 {name} 的 BaiShou 长期记忆",
  "topbar.workbench": "工作台",
  "topbar.workbenchTitle": "切换右侧工作台 (Ctrl+\\)",

  // Sidebar
  "sidebar.navLabel": "主导航",
  "sidebar.masterSub": "Master · BaiShou 记忆",
  "sidebar.masterLock": "主锚点 · 不可删除 · 统管全局长期记忆",
  "sidebar.manageMemory": "管理 Hino 记忆",
  "sidebar.newTask": "新任务",
  "sidebar.newTaskTitle": "新建任务 (Ctrl+N)",
  "sidebar.memoryTitle": "打开长期记忆",
  "sidebar.addBot": "新建人物",
  "sidebar.editBot": "编辑",
  "sidebar.deleteBot": "删除",
  "sidebar.scopeCurrent": "当前",
  "sidebar.scopeAll": "全部",
  "sidebar.emptyTasks": "暂无任务，点击上方「新任务」开始。",
  "sidebar.untitledTask": "未命名任务",
  "sidebar.running": "执行中",
  "sidebar.waitingApproval": "等待审批",
  "sidebar.rename": "重命名",
  "sidebar.delete": "删除",
  "sidebar.settings": "设置",
  "sidebar.switchToLight": "切至和纸浅色",
  "sidebar.switchToDark": "切至暖炭深色",

  // Composer
  "composer.placeholder": "和 {name} 说点什么...",
  "composer.attach": "添加附件",
  "composer.selectModel": "选择模型",
  "composer.noModels": "尚未配置模型，请前往设置添加。",
  "composer.openModelSettings": "模型与网关设置",
  "composer.permAuto": "自动",
  "composer.permFull": "完全",
  "composer.permAsk": "询问",
  "composer.permTitle": "工具权限模式（点击切换）",
  "composer.stop": "停止",
  "composer.send": "发送",
  "composer.dropHint": "松开以添加文件或图片",

  // Workbench
  "wb.artifactsTitle": "产物预览",
  "wb.filesTitle": "工作区与附件",
  "wb.activityTitle": "执行轨迹",
  "wb.hideOrb": "隐藏伴生光球",
  "wb.showOrb": "召唤伴生光球",
  "wb.collapse": "收起工作台",
  "wb.emptyArtifactsTitle": "还没有生成产物",
  "wb.emptyArtifactsSub": "当 Agent 写入代码、报告、图表或图片时，这里会自动收集并支持实时预览。",
  "wb.convAttachments": "本对话附件",
  "wb.noAttachments": "本对话还没有发送过附件。",
  "wb.workspaceFiles": "工作区文件",
  "wb.workspaceEmpty": "开始对话后，这里会显示当前执行目录中的文件。",
  "wb.undoTitle": "任务文件改动",
  "wb.undoGit": "Git 全追踪",
  "wb.undoGitScope": "追踪 Git 可见的文件变更，包括 Shell 和脚本。",
  "wb.undoSnapshot": "轻量快照（仅 Write/Edit，不含 Shell）",
  "wb.undoRun": "撤销本轮文件改动",
  "wb.undoConfirm": "确认撤销",
  "wb.undoCancel": "取消",
  "wb.undoPrompt": "恢复任务开始前的文件内容？",
  "wb.undoReverted": "已撤销",
  "wb.undoConflict": "撤销冲突",
  "wb.undoUnavailable": "无法撤销",
  "wb.undoCreated": "新增",
  "wb.undoModified": "修改",
  "wb.undoDeleted": "删除",
  "wb.undoOmitted": "无法恢复的文件",
  "wb.noActivityTitle": "尚无执行轨迹",
  "wb.noActivitySub": "当 Agent 调用工具、阅读文件或思考时，每一步都会实时记录在这里。",
  "wb.revealFolder": "在文件夹中显示",
  "wb.openExternal": "系统程序打开",
  "wb.clickPreview": "点击在工作台预览",

  // Timeline & PlanBar
  "plan.inProgress": "进行中",
  "plan.completed": "已完成",
  "timeline.running": "正在执行中…",
  "timeline.stepsDone": "已完成 {n} 个步骤",
  "timeline.toolCalls": "{n} 次工具调用",
  "timeline.thinking": "思考过程",
  "timeline.autoAllowed": "已按本会话规则自动允许",

  // Command Palette
  "palette.placeholder": "搜索任务、切换人物，或执行快捷命令…",
  "palette.actions": "快捷命令",
  "palette.spaces": "人物空间",
  "palette.recent": "最近任务",
  "palette.newChat": "新建对话",
  "palette.toggleWorkbench": "切换右侧工作台",
  "palette.openWorkspace": "设置执行目录",
  "palette.openMemory": "打开 BaiShou 记忆管理",
  "palette.switchToLight": "切换到和纸浅色",
  "palette.switchToDark": "切换到暖炭深色",
  "palette.fullSearch": "全文搜索历史消息",
  "palette.openSettings": "打开控制中心",
  "palette.empty": "没有匹配的命令或任务",

  // Settings
  "settings.title": "控制中心",
  "settings.desc": "外观美学、模型通道、长期记忆与本地扩展。",
  "settings.close": "关闭设置",
  "settings.navAppearance": "外观与主题",
  "settings.navAgent": "模型与网关",
  "settings.navMemory": "长期记忆",
  "settings.navPlugins": "插件管理",
  "settings.navImport": "导入 Claude Code",
  "settings.appearanceTitle": "让这里更像你的安静工作台",
  "settings.appearanceSub": "柔和的和纸浅色与沉静的暖炭深色，叠加通透毛玻璃与柔和琥珀光影，照顾每一次长时间阅读与思考。",
  "settings.themeLight": "和纸浅色",
  "settings.themeLightSub": "温润白纸，纸面柔和反光",
  "settings.themeDark": "暖炭深色",
  "settings.themeDarkSub": "深夜暖墨，柔和琥珀微光",
  "settings.themeSystem": "跟随系统",
  "settings.themeSystemSub": "随 Windows 昼夜自动切换",
  "settings.languageLabel": "界面语言与字体",
  "settings.languageSub": "全局切换界面语言，并自动匹配对应的高雅衬线与无衬线排版字体。",
  "settings.displayName": "迎宾称呼",
  "settings.displayNameOpt": "显示在光球下方的时段问候中",
  "settings.displayNamePlaceholder": "留空则只显示时段问候",
  "settings.wardrobeTitle": "光球装扮",
  "settings.wardrobeSubManual": "首页大光球与工作台伴生球同步换装，实时生效。",
  "settings.wardrobeSubAuto": "智能随境已开启 · 当前：{reason}",
  "settings.doubleClickToggle": "双击光球换装",
  "settings.autoTitle": "智能随境（自动换装）",
  "settings.autoDesc": "工作中自动架上金丝眼镜，清晨嫩芽 · 午后贝雷帽 · 暮色光环 · 深夜星月睡帽。",
  "orb.toastNone": "恢复素颜",
  "orb.toastWear": "换上 · {label}",
} as const;

const JA_MESSAGES: Record<MessageKey, string> = {
  "session.personal": "Hino 個人メモリ",
  "session.task": "タスク · 会話内の文脈のみ",
  "plan.title": "計画",
  "plan.progress": "{done}/{total} ステップ完了",
  "plan.activeProgress": "{action}（{done}/{total}）",
  // Topbar
  "topbar.expandSidebar": "サイドバーを開く",
  "topbar.collapseSidebar": "サイドバーを閉じる",
  "topbar.selectSpace": "スペースを選択",
  "topbar.spaces": "スペース",
  "topbar.primarySpace": "メイン",
  "topbar.editBot": "この人物を編集",
  "topbar.newBot": "新しい人物を作成",
  "topbar.defaultWorkspace": "既定フォルダ",
  "topbar.workspaceTitle": "作業ディレクトリ：{dir}（クリックで変更）",
  "topbar.searchTitle": "コマンドとタスク検索 (Ctrl+K)",
  "topbar.memory": "記憶",
  "topbar.memoryTitle": "{name} の BaiShou 長期記憶を開く",
  "topbar.workbench": "ワークベンチ",
  "topbar.workbenchTitle": "右ワークベンチを切替 (Ctrl+\\)",

  // Sidebar
  "sidebar.navLabel": "メインナビゲーション",
  "sidebar.masterSub": "Master · BaiShou 記憶",
  "sidebar.masterLock": "マスターアンカー・削除不可・長期記憶を統括",
  "sidebar.manageMemory": "Hino の記憶を管理",
  "sidebar.newTask": "新規タスク",
  "sidebar.newTaskTitle": "新規タスク (Ctrl+N)",
  "sidebar.memoryTitle": "長期記憶を開く",
  "sidebar.addBot": "新しい人物",
  "sidebar.editBot": "編集",
  "sidebar.deleteBot": "削除",
  "sidebar.scopeCurrent": "現在",
  "sidebar.scopeAll": "すべて",
  "sidebar.emptyTasks": "タスクはまだありません。「新規タスク」から始めましょう。",
  "sidebar.untitledTask": "無題のタスク",
  "sidebar.running": "実行中",
  "sidebar.waitingApproval": "承認待ち",
  "sidebar.rename": "名前を変更",
  "sidebar.delete": "削除",
  "sidebar.settings": "設定",
  "sidebar.switchToLight": "和紙ライトへ切替",
  "sidebar.switchToDark": "暖炭ダークへ切替",

  // Composer
  "composer.placeholder": "{name} に話しかける…",
  "composer.attach": "ファイルを添付",
  "composer.selectModel": "モデルを選択",
  "composer.noModels": "モデルが未設定です。設定から追加してください。",
  "composer.openModelSettings": "モデルとゲートウェイ設定",
  "composer.permAuto": "自動",
  "composer.permFull": "全許可",
  "composer.permAsk": "確認",
  "composer.permTitle": "ツール権限モード（クリックで切替）",
  "composer.stop": "停止",
  "composer.send": "送信",
  "composer.dropHint": "ドロップしてファイルや画像を追加",

  // Workbench
  "wb.artifactsTitle": "成果物プレビュー",
  "wb.filesTitle": "ワークスペースと添付",
  "wb.activityTitle": "実行ログ",
  "wb.hideOrb": "オーブをしまう",
  "wb.showOrb": "オーブを呼ぶ",
  "wb.collapse": "ワークベンチを閉じる",
  "wb.emptyArtifactsTitle": "まだ成果物はありません",
  "wb.emptyArtifactsSub": "Agent がコードやレポート、画像を生成すると、ここに自動で集約されプレビューできます。",
  "wb.convAttachments": "この会話の添付",
  "wb.noAttachments": "添付ファイルはまだありません。",
  "wb.workspaceFiles": "ワークスペースファイル",
  "wb.workspaceEmpty": "会話を始めると、現在の作業ディレクトリのファイルが表示されます。",
  "wb.undoTitle": "タスクのファイル変更",
  "wb.undoGit": "Git 全追跡",
  "wb.undoGitScope": "Shell やスクリプトを含む、Git で検出できるファイル変更を追跡します。",
  "wb.undoSnapshot": "軽量スナップショット（Write/Edit のみ、Shell は対象外）",
  "wb.undoRun": "このタスクの変更を元に戻す",
  "wb.undoConfirm": "元に戻す",
  "wb.undoCancel": "キャンセル",
  "wb.undoPrompt": "タスク開始前のファイル内容に戻しますか？",
  "wb.undoReverted": "復元済み",
  "wb.undoConflict": "復元の競合",
  "wb.undoUnavailable": "復元不可",
  "wb.undoCreated": "追加",
  "wb.undoModified": "変更",
  "wb.undoDeleted": "削除",
  "wb.undoOmitted": "復元できないファイル",
  "wb.noActivityTitle": "実行履歴はまだありません",
  "wb.noActivitySub": "ツール呼び出しや思考の軌跡がリアルタイムでここに記録されます。",
  "wb.revealFolder": "フォルダで表示",
  "wb.openExternal": "既定のアプリで開く",
  "wb.clickPreview": "ワークベンチでプレビュー",

  // Timeline & PlanBar
  "plan.inProgress": "進行中",
  "plan.completed": "完了",
  "timeline.running": "処理しています…",
  "timeline.stepsDone": "{n} ステップ完了",
  "timeline.toolCalls": "ツール呼び出し {n} 回",
  "timeline.thinking": "思考プロセス",
  "timeline.autoAllowed": "このセッションのルールにより自動許可",

  // Command Palette
  "palette.placeholder": "タスク検索、スペース切替、クイックコマンド…",
  "palette.actions": "クイックコマンド",
  "palette.spaces": "スペース",
  "palette.recent": "最近のタスク",
  "palette.newChat": "新しい会話",
  "palette.toggleWorkbench": "ワークベンチを切替",
  "palette.openWorkspace": "作業ディレクトリを設定",
  "palette.openMemory": "BaiShou 長期記憶を開く",
  "palette.switchToLight": "和紙ライトに切替",
  "palette.switchToDark": "暖炭ダークに切替",
  "palette.fullSearch": "履歴メッセージを全文検索",
  "palette.openSettings": "コントロールセンターを開く",
  "palette.empty": "一致するコマンドやタスクがありません",

  // Settings
  "settings.title": "コントロールセンター",
  "settings.desc": "外観デザイン、モデル経路、長期記憶、ローカル拡張を管理します。",
  "settings.close": "設定を閉じる",
  "settings.navAppearance": "外観とテーマ",
  "settings.navAgent": "モデルとゲートウェイ",
  "settings.navMemory": "長期記憶",
  "settings.navPlugins": "プラグイン",
  "settings.navImport": "Claude Code を読込",
  "settings.appearanceTitle": "静かで心地よい、あなたの書斎へ",
  "settings.appearanceSub": "柔らかな和紙ライトと落ち着いた暖炭ダーク。澄んだガラスと琥珀の光で、長い思索にも優しい空間を。",
  "settings.themeLight": "和紙ライト",
  "settings.themeLightSub": "温かな和紙の質感と柔らかな光",
  "settings.themeDark": "暖炭ダーク",
  "settings.themeDarkSub": "深い墨色と穏やかな琥珀の灯り",
  "settings.themeSystem": "システムに従う",
  "settings.themeSystemSub": "Windows の昼夜設定に自動連動",
  "settings.languageLabel": "表示言語と書体",
  "settings.languageSub": "UI 全体の言語を切り替え、その言語に最も美しい明朝・セリフ書体を適用します。",
  "settings.displayName": "呼び名",
  "settings.displayNameOpt": "トップ画面の挨拶に表示されます",
  "settings.displayNamePlaceholder": "空欄の場合は挨拶のみ表示",
  "settings.wardrobeTitle": "オーブの装い",
  "settings.wardrobeSubManual": "メインとワークベンチのオーブが同時に着替えます。",
  "settings.wardrobeSubAuto": "オート切替オン · 現在：{reason}",
  "settings.doubleClickToggle": "ダブルクリックで着替え",
  "settings.autoTitle": "シーン自動（オート着替え）",
  "settings.autoDesc": "作業中は金縁メガネ、朝は若葉・昼はベレー帽・夕方は光輪・深夜は星月ナイトキャップ。",
  "orb.toastNone": "そのままの姿に",
  "orb.toastWear": "着替え · {label}",
};

const EN_MESSAGES: Record<MessageKey, string> = {
  "session.personal": "Hino personal memory",
  "session.task": "Task · Session context only",
  "plan.title": "Plan",
  "plan.progress": "{done}/{total} steps complete",
  "plan.activeProgress": "{action} ({done}/{total})",
  // Topbar
  "topbar.expandSidebar": "Expand sidebar",
  "topbar.collapseSidebar": "Collapse sidebar",
  "topbar.selectSpace": "Switch persona space",
  "topbar.spaces": "Spaces",
  "topbar.primarySpace": "Primary",
  "topbar.editBot": "Edit persona",
  "topbar.newBot": "New persona",
  "topbar.defaultWorkspace": "Default folder",
  "topbar.workspaceTitle": "Working directory: {dir} (click to change)",
  "topbar.searchTitle": "Command palette & search (Ctrl+K)",
  "topbar.memory": "Memory",
  "topbar.memoryTitle": "Open {name}'s BaiShou long-term memory",
  "topbar.workbench": "Workbench",
  "topbar.workbenchTitle": "Toggle workbench (Ctrl+\\)",

  // Sidebar
  "sidebar.navLabel": "Main navigation",
  "sidebar.masterSub": "Master · BaiShou Memory",
  "sidebar.masterLock": "Master anchor · Protected · Manages long-term memory",
  "sidebar.manageMemory": "Manage Hino Memory",
  "sidebar.newTask": "New Task",
  "sidebar.newTaskTitle": "New task (Ctrl+N)",
  "sidebar.memoryTitle": "Open long-term memory",
  "sidebar.addBot": "New persona",
  "sidebar.editBot": "Edit",
  "sidebar.deleteBot": "Delete",
  "sidebar.scopeCurrent": "Here",
  "sidebar.scopeAll": "All",
  "sidebar.emptyTasks": "No tasks yet. Click \"New Task\" above to begin.",
  "sidebar.untitledTask": "Untitled task",
  "sidebar.running": "Running",
  "sidebar.waitingApproval": "Approval needed",
  "sidebar.rename": "Rename",
  "sidebar.delete": "Delete",
  "sidebar.settings": "Settings",
  "sidebar.switchToLight": "Switch to Washi Light",
  "sidebar.switchToDark": "Switch to Warm Charcoal",

  // Composer
  "composer.placeholder": "Message {name}...",
  "composer.attach": "Attach files",
  "composer.selectModel": "Select model",
  "composer.noModels": "No models configured yet. Add one in Settings.",
  "composer.openModelSettings": "Models & Gateways",
  "composer.permAuto": "Auto",
  "composer.permFull": "Full",
  "composer.permAsk": "Ask",
  "composer.permTitle": "Tool permission mode (click to cycle)",
  "composer.stop": "Stop",
  "composer.send": "Send",
  "composer.dropHint": "Drop files or images to attach",

  // Workbench
  "wb.artifactsTitle": "Artifact preview",
  "wb.filesTitle": "Workspace & attachments",
  "wb.activityTitle": "Execution trace",
  "wb.hideOrb": "Tuck companion orb",
  "wb.showOrb": "Summon companion orb",
  "wb.collapse": "Collapse workbench",
  "wb.emptyArtifactsTitle": "No artifacts yet",
  "wb.emptyArtifactsSub": "Code, reports, diagrams, and images created by the Agent appear here with live preview.",
  "wb.convAttachments": "Attachments",
  "wb.noAttachments": "No files attached in this thread yet.",
  "wb.workspaceFiles": "Workspace files",
  "wb.workspaceEmpty": "Files in the active working directory will appear once a conversation starts.",
  "wb.undoTitle": "Task file changes",
  "wb.undoGit": "Git full tracking",
  "wb.undoGitScope": "Tracks changes visible to Git, including Shell and scripts.",
  "wb.undoSnapshot": "Lightweight snapshot (Write/Edit only, excludes Shell)",
  "wb.undoRun": "Undo task file changes",
  "wb.undoConfirm": "Confirm undo",
  "wb.undoCancel": "Cancel",
  "wb.undoPrompt": "Restore file contents from before this task?",
  "wb.undoReverted": "Reverted",
  "wb.undoConflict": "Undo conflict",
  "wb.undoUnavailable": "Undo unavailable",
  "wb.undoCreated": "Added",
  "wb.undoModified": "Modified",
  "wb.undoDeleted": "Deleted",
  "wb.undoOmitted": "Files that cannot be restored",
  "wb.noActivityTitle": "No activity yet",
  "wb.noActivitySub": "Tool calls, file reads, and reasoning steps appear here in real time.",
  "wb.revealFolder": "Reveal in folder",
  "wb.openExternal": "Open with system app",
  "wb.clickPreview": "Preview in Workbench",

  // Timeline & PlanBar
  "plan.inProgress": "In progress",
  "plan.completed": "Done",
  "timeline.running": "Working…",
  "timeline.stepsDone": "{n} steps completed",
  "timeline.toolCalls": "{n} tool calls",
  "timeline.thinking": "Reasoning",
  "timeline.autoAllowed": "Auto-allowed for this session",

  // Command Palette
  "palette.placeholder": "Search tasks, switch spaces, or run commands…",
  "palette.actions": "Quick Actions",
  "palette.spaces": "Spaces",
  "palette.recent": "Recent Tasks",
  "palette.newChat": "New conversation",
  "palette.toggleWorkbench": "Toggle workbench",
  "palette.openWorkspace": "Choose working directory",
  "palette.openMemory": "Open BaiShou Memory",
  "palette.switchToLight": "Switch to Washi Light",
  "palette.switchToDark": "Switch to Warm Charcoal",
  "palette.fullSearch": "Search all messages",
  "palette.openSettings": "Open Control Center",
  "palette.empty": "No matching commands or tasks",

  // Settings
  "settings.title": "Control Center",
  "settings.desc": "Aesthetics, model gateways, long-term memory, and local extensions.",
  "settings.close": "Close settings",
  "settings.navAppearance": "Appearance",
  "settings.navAgent": "Models & Gateways",
  "settings.navMemory": "Long-Term Memory",
  "settings.navPlugins": "Plugins",
  "settings.navImport": "Import Claude Code",
  "settings.appearanceTitle": "Make this feel like your quiet studio",
  "settings.appearanceSub": "Warm Washi light and calm charcoal dark paired with frosted glass and amber light for long focus.",
  "settings.themeLight": "Washi Light",
  "settings.themeLightSub": "Warm paper tone with soft daylight sheen",
  "settings.themeDark": "Warm Charcoal",
  "settings.themeDarkSub": "Deep ink canvas with gentle amber glow",
  "settings.themeSystem": "Follow System",
  "settings.themeSystemSub": "Matches Windows light and dark mode",
  "settings.languageLabel": "Language & Typography",
  "settings.languageSub": "Switch interface language globally with tailored editorial serif & sans typefaces.",
  "settings.displayName": "Greeting name",
  "settings.displayNameOpt": "Shown in the literary greeting below the orb",
  "settings.displayNamePlaceholder": "Leave blank for greeting only",
  "settings.wardrobeTitle": "Orb Wardrobe",
  "settings.wardrobeSubManual": "Syncs live across both the welcome orb and workbench companion.",
  "settings.wardrobeSubAuto": "Smart Auto active · Now: {reason}",
  "settings.doubleClickToggle": "Double-click orb to swap",
  "settings.autoTitle": "Contextual Auto Dress-Up",
  "settings.autoDesc": "Wire glasses while working · Morning sprout · Afternoon beret · Twilight halo · Late-night cap.",
  "orb.toastNone": "Back to natural",
  "orb.toastWear": "Wearing · {label}",
};

const TABLES: Record<AppLocale, Record<MessageKey, string>> = {
  "zh-CN": ZH_MESSAGES,
  ja: JA_MESSAGES,
  en: EN_MESSAGES,
};

export function t(
  locale: AppLocale,
  key: MessageKey,
  params?: Record<string, string | number>,
): string {
  const table = TABLES[locale] ?? ZH_MESSAGES;
  let text = table[key] ?? ZH_MESSAGES[key];
  if (params) {
    for (const [k, v] of Object.entries(params)) {
      text = text.replace(`{${k}}`, String(v));
    }
  }
  return text;
}

const ORB_LABELS: Record<
  AppLocale,
  Record<OrbAccessoryId, { label: string; tagline: string }>
> = {
  "zh-CN": {
    none: { label: "素颜", tagline: "纯粹琥珀光球" },
    crown: { label: "浮空小金冠", tagline: "总管家暖金仪式感" },
    beret: { label: "文艺贝雷帽", tagline: "和纸画室斜扣软呢" },
    glasses: { label: "金丝眼镜", tagline: "复古圆框追随眼神" },
    halo: { label: "琉璃光环", tagline: "轻浮微光守护环" },
    sprout: { label: "青瓷嫩芽", tagline: "治愈系双叶小萌芽" },
    headphones: { label: "复古耳机", tagline: "暖银皮质松弛陪伴" },
    nightcap: { label: "星月睡帽", tagline: "深夜绒帽与摇曳小星" },
    catears: { label: "琉璃猫耳", tagline: "琥珀玻璃灵动猫耳" },
    astronaut: { label: "宇航员头盔", tagline: "星际玻璃面罩探索者" },
  },
  ja: {
    none: { label: "素のまま", tagline: "澄んだ琥珀オーブ" },
    crown: { label: "小さな金冠", tagline: "総執事の静かな誇り" },
    beret: { label: "ベレー帽", tagline: "和紙アトリエの装い" },
    glasses: { label: "金縁メガネ", tagline: "視線を追う丸眼鏡" },
    halo: { label: "硝子の光輪", tagline: "淡く揺らぐ守護輪" },
    sprout: { label: "青磁の若葉", tagline: "息づく小さな双葉" },
    headphones: { label: "ヘッドホン", tagline: "穏やかな音の相棒" },
    nightcap: { label: "星月ナイト帽", tagline: "深夜に揺れる星飾り" },
    catears: { label: "硝子の猫耳", tagline: "琥珀硝子の小さな耳" },
    astronaut: { label: "宇宙ヘルム", tagline: "星を巡る硝子ドーム" },
  },
  en: {
    none: { label: "Natural", tagline: "Pure amber glass orb" },
    crown: { label: "Mini Crown", tagline: "Floating brushed gold" },
    beret: { label: "Studio Beret", tagline: "Tilted wool atelier look" },
    glasses: { label: "Wire Glasses", tagline: "Follows your gaze" },
    halo: { label: "Glass Halo", tagline: "Luminous guardian ring" },
    sprout: { label: "Celadon Sprout", tagline: "Fresh twin-leaf bud" },
    headphones: { label: "Headphones", tagline: "Warm silver & leather" },
    nightcap: { label: "Star Nightcap", tagline: "Cozy late-night companion" },
    catears: { label: "Glass Ears", tagline: "Translucent amber cat ears" },
    astronaut: { label: "Space Helmet", tagline: "Crystal visor explorer" },
  },
};

export function getOrbAccessoryCopy(
  locale: AppLocale,
  id: OrbAccessoryId,
): { label: string; tagline: string } {
  return (ORB_LABELS[locale] ?? ORB_LABELS["zh-CN"])[id];
}

export function getLocalizedAutoReason(
  locale: AppLocale,
  active: boolean,
  hour: number = new Date().getHours(),
): string {
  if (locale === "ja") {
    if (active) return "作業中 · 金縁メガネ";
    if (hour >= 23 || hour < 6) return "深夜 · 星月ナイト帽";
    if (hour >= 6 && hour < 10) return "朝 · 青磁の若葉";
    if (hour >= 10 && hour < 17) return "午後 · ベレー帽";
    return "夕暮れ · 硝子の光輪";
  }
  if (locale === "en") {
    if (active) return "Working · Wire Glasses";
    if (hour >= 23 || hour < 6) return "Late night · Star Nightcap";
    if (hour >= 6 && hour < 10) return "Morning · Celadon Sprout";
    if (hour >= 10 && hour < 17) return "Afternoon · Studio Beret";
    return "Evening · Glass Halo";
  }
  if (active) return "工作中 · 金丝眼镜";
  if (hour >= 23 || hour < 6) return "深夜陪伴 · 星月睡帽";
  if (hour >= 6 && hour < 10) return "清晨时刻 · 青瓷嫩芽";
  if (hour >= 10 && hour < 17) return "午后画室 · 文艺贝雷帽";
  return "暮色微光 · 琉璃光环";
}

type GreetingTuple = [string, string, string];

const GREETINGS: Record<
  AppLocale,
  {
    dawn: GreetingTuple;
    morning: GreetingTuple;
    noon: GreetingTuple;
    afternoon: GreetingTuple;
    evening: GreetingTuple;
    night: GreetingTuple;
  }
> = {
  "zh-CN": {
    dawn: ["万物尚眠", "长夜未央", "微明将至"],
    morning: ["天光初醒", "新日如纸", "晨露未晞"],
    noon: ["日影正中", "光阴小憩", "半日清欢"],
    afternoon: ["日光缓行", "风静思澄", "浮生半日"],
    evening: ["暮色四合", "灯火可亲", "晚风入室"],
    night: ["夜色如水", "星河渐沉", "万籁俱寂"],
  },
  ja: {
    dawn: ["暁の気配", "夜は静かに", "白む空へ"],
    morning: ["朝の光", "澄んだ始まり", "新しい頁"],
    noon: ["日差しの頃", "ひと息の刻", "穏やかな昼"],
    afternoon: ["午後の余白", "風静かに", "思索の午後"],
    evening: ["暮れゆく空", "灯りの頃", "宵の静けさ"],
    night: ["星月夜", "深い夜の底", "静寂の中で"],
  },
  en: {
    dawn: ["Before first light", "Still of dawn", "Quiet horizon"],
    morning: ["Fresh page", "Morning light", "Clear beginnings"],
    noon: ["Midday pause", "Quiet zenith", "Steady light"],
    afternoon: ["Slow afternoon", "Calm focus", "Open margin"],
    evening: ["Dusk settles", "Warm lantern", "Evening calm"],
    night: ["Still waters", "Quiet hours", "Under starlight"],
  },
};

export interface LocalizedGreetingParts {
  phrase: string;
  separator: string;
  name: string;
}

export function pickLocalizedGreetingParts(
  locale: AppLocale,
  hour: number,
  seed: number,
  displayName: string,
): LocalizedGreetingParts {
  const bank = GREETINGS[locale] ?? GREETINGS["zh-CN"];
  let list: GreetingTuple;
  if (hour < 5) list = bank.dawn;
  else if (hour < 11) list = bank.morning;
  else if (hour < 14) list = bank.noon;
  else if (hour < 18) list = bank.afternoon;
  else if (hour < 22) list = bank.evening;
  else list = bank.night;

  const phrase = list[Math.abs(seed) % list.length];
  const name = displayName.trim();
  if (!name) return { phrase, separator: "", name: "" };
  if (locale === "en") return { phrase, separator: ", ", name };
  if (locale === "ja") return { phrase, separator: "、", name };
  return { phrase, separator: "，", name };
}

export function pickLocalizedGreeting(
  locale: AppLocale,
  hour: number,
  seed: number,
  displayName: string,
): string {
  const { phrase, separator, name } = pickLocalizedGreetingParts(
    locale,
    hour,
    seed,
    displayName,
  );
  return name ? `${phrase}${separator}${name}` : phrase;
}
