// バックエンド (src/webui/view.rs の `ViewState`) から届く状態の型
//
// 型は Rust から生成した generated/ にあり、手では書かない。画面が使うものだけをここから公開する
// 生成は `cargo test --features ts-export` (docs/dev/quality.md の「画面の型の生成」)

export type { FileView } from "./generated/FileView";
export type { GlossaryRowView } from "./generated/GlossaryRowView";
export type { GlossaryView } from "./generated/GlossaryView";
export type { HistoryRowView } from "./generated/HistoryRowView";
export type { HistoryView } from "./generated/HistoryView";
export type { HotkeySlot } from "./generated/HotkeySlot";
export type { OptionView } from "./generated/OptionView";
export type { PathView } from "./generated/PathView";
export type { SettingToggle } from "./generated/SettingToggle";
export type { SettingsView } from "./generated/SettingsView";
export type { ViewState } from "./generated/ViewState";
export type { WorkspaceMode } from "./generated/WorkspaceMode";
