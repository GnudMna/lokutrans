// 右クリックのメニュー
//
// WebView2 の既定メニューには再読み込みや印刷が混ざり、項目を絞れない
// 貼り付けのある編集欄だけ既定のメニューを使い、それ以外は「コピー」と「すべて選択」の自前のメニューを出す

// ======================================================================
// 定数
// ======================================================================

/** 画面の端からメニューを離す余白 (px) */
const EDGE = 4;

// ======================================================================
// 描画
// ======================================================================

let menu: HTMLDivElement | null = null;

function closeMenu() {
  menu?.remove();
  menu = null;
}

/** 項目を 1 つ作る。押すとメニューを閉じてから操作する */
function item(label: string, enabled: boolean, action: () => void): HTMLButtonElement {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "context-item";
  button.textContent = label;
  button.disabled = !enabled;
  // mousedown で既存の選択と焦点を保つ
  button.addEventListener("mousedown", (event) => {
    event.preventDefault();
  });
  button.addEventListener("click", () => {
    closeMenu();
    action();
  });
  return button;
}

/** 選択中の文字列。テキスト欄の中の選択も含める */
function selectedText(field: HTMLTextAreaElement | HTMLInputElement | null): string {
  if (field) {
    return field.value.slice(field.selectionStart ?? 0, field.selectionEnd ?? 0);
  }
  return window.getSelection()?.toString() ?? "";
}

function openMenu(x: number, y: number, field: HTMLTextAreaElement | HTMLInputElement | null) {
  closeMenu();
  const hasSelection = selectedText(field) !== "";
  const next = document.createElement("div");
  next.className = "context-menu";
  next.setAttribute("role", "menu");
  next.append(
    item("コピー", hasSelection, () => document.execCommand("copy")),
    item("すべて選択", true, () => {
      if (field) {
        field.focus();
        field.select();
      } else {
        document.execCommand("selectAll");
      }
    }),
  );
  document.body.append(next);
  const left = Math.min(x, window.innerWidth - next.offsetWidth - EDGE);
  const top = Math.min(y, window.innerHeight - next.offsetHeight - EDGE);
  next.style.left = `${Math.max(EDGE, left)}px`;
  next.style.top = `${Math.max(EDGE, top)}px`;
  menu = next;
}

// ======================================================================
// 操作
// ======================================================================

/** 右クリックのメニューを差し替える。起動時に 1 度だけ呼ぶ */
export function installContextMenu() {
  document.addEventListener("contextmenu", (event) => {
    const target = event.target;
    const field =
      target instanceof HTMLTextAreaElement ||
      (target instanceof HTMLInputElement && target.type !== "checkbox" && target.type !== "radio")
        ? target
        : null;
    if (field && !field.readOnly && !field.disabled) {
      closeMenu();
      return;
    }
    event.preventDefault();
    if (field || selectedText(null) !== "") {
      openMenu(event.clientX, event.clientY, field);
    } else {
      closeMenu();
    }
  });
  document.addEventListener("mousedown", (event) => {
    if (!(event.target instanceof Element && event.target.closest(".context-menu"))) {
      closeMenu();
    }
  });
  document.addEventListener("keydown", closeMenu);
  window.addEventListener("blur", closeMenu);
  window.addEventListener("resize", closeMenu);
}
