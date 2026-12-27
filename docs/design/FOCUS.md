# 键盘焦点

照 Base UI（shadcn 现在底下那层，1.9）的行为做：用键盘能走到每个控件、看得见焦点在哪、弹出层接住焦点再还回来。代码在 `src/design/focus.rs`（共用机制）、`src/design/menu.rs`（菜单的键盘）、`src/regions.rs`（窗口分区）。

## 焦点环（`:focus-visible`）

- 最近一次输入是按键时，有焦点的控件显示焦点环；鼠标一按就藏起来（`focus::root` 在窗口根上记）。GPUI 自带的 `last_input_was_keyboard` 鼠标一动就变，浏览器的 `:focus-visible` 要等点击，所以自己记。
- 外观：控件外面 3pt 的 `ring/50` 空心圆角框（`focus::ring` / `focus::halo`），从边框外沿往外量；有边的控件（所有按钮都有透明 1px 边、输入框、选择框、分段）边同时换成 `ring`，destructive 按钮换成 `destructive/40` 边、`destructive/20` 环（`focus::Tint`）。GPUI 的扩散阴影会把透明底控件整块涂灰，所以画成叠在上面的一圈。
- 鼠标点按钮不把焦点拿走（macOS 和 Safari 的做法）：正在写的文档点顶栏按钮，光标还在原处。键盘用 Tab 走到按钮上，↩ 在按下时点它、空格在松开时点它（原生 `<button>` 和 Base UI `useButton` 一样；↩ 由 `Button::on_click` 自己在按下时接，空格用 GPUI 自带的键盘点击）。别处的可点区域（`Focusable`、`Swatch`、`Field::select`）两个键都在松开时点。

## Tab 顺序

- 窗口根（`focus::root`）接住没人用的 Tab / ⇧Tab，按绘制顺序走：侧栏、顶栏、正文。编辑器自己用 Tab（缩进），表格用 Tab 在单元格之间走，带 `tab_events` 的输入框自己处理；这些地方的 Tab 不会被拿走。
- 进 Tab 顺序的：`Button`、`Toggle`、`Swatch`（都不含禁用的）、`TextField`、编辑器本身、`focus::focusable` 包起来的可点区域（设置页的开关 `settings::switch`、确认框的「不再提示」、侧栏底部的「设置」、文档顶栏和文件夹页的面包屑及其「…」、组件库的复选框和开关）、`Segment`。键盘菜单里的行只用方向键走，不在 Tab 顺序里。
- 选择框的触发框（`Field::select`）是控件：Tab 能到，↩ / 空格打开。设置页的下拉（`design::Select`：主题、界面语言、偏好）照 Base UI Select：↩ / 空格 / ↑ ↓ 打开收起的下拉，键盘移进列表（触发框的焦点环随之消失）；列表里 ↑ ↓ 选行（主题边选边预览，到头停住），↩ / 空格选中并关上，Esc 关上，焦点回到触发框。鼠标点开时列表接键盘、哪里都不显示焦点环，关上后焦点回到原处。字体的下拉带搜索框，另算。
- 外层的按键处理用掉了 ↩ / 空格（下拉里选中了一行）时调 `focus::eat_key_up`：同一下松键不再点到焦点所在的控件（GPUI 的键盘点击在松键时触发，否则刚关上的下拉又被点开）。
- 外面有裁剪（`overflow_hidden`）的一排控件，裁剪框四周各让出 `focus::RING_W` 再用负外边距收回，位置不变、焦点环不被切（面包屑）。
- 只负责画的控件（`Switch`、`Checkbox`、`Radio`）由调用方接点击的那一层拿焦点：用 `focus::focusable(div().id(…)…, 圆角)` 包起来，↩ / 空格就是点它，焦点环画在这一层外面。复选框和单选的行加 `.space_only()`：照 Base UI 只认空格，↩ 交给外面（对话框的默认动作，如确认框的「不再提示」）。点击用 `Focusable::on_click` 接，不要挂在里面的 div 上。再用 `.kind(focus::Kind::Switch(开)` / `Check { on, partial }` / `Radio(选中))` 说明它画的是什么：GPUI Kit 的对应根（`gpui_base::Switch` / `Checkbox` / `Radio`，无样式）铺在这一层上，拿焦点、接点击，读屏读出开关、复选框、单选和它的状态；样子、焦点环、悬停和方向键仍是这一层的。`Segment` 自己就铺 Kit 的 `Tab`，带键的 `Slider` 铺 Kit 的滑块根（方向键、Page Up / Down、Home / End 和读屏的增减由它接，⇧ 加方向键十步是我们的）。

## 一组一个停靠点（`focus::Roving`）

- roving focus（Base UI 的 `RadioGroup`、`ToggleGroup`、`Tabs`）：整组只占一个 Tab 停靠点，Tab 进来落在选中的那个（没有选中的就第一个；组里有焦点时就是那个），← → ↑ ↓ 在组内移动（跳过禁用的，到头绕回），Home / End 到首尾。
- `.picks()`：方向键落到哪个就选哪个（RadioGroup：Base UI 的单选拿到焦点就选中）；不加时只移动焦点，↩ / 空格才选（ToggleGroup、Tabs：Base UI `Tabs.List` 的 `activateOnFocus` 默认关）。
- 成员是组里的 `Segment` 和 `Focusable`（`.picked(选中)`、`.disabled(…)`、`.on_click(…)`：方向键选中时调用的就是这个点击）。
- `design::ToggleGroup` 自带一层 `Roving`，它的 `Toggle` 是成员；`on_move` 等于 `.picks()`（工具栏、属性面板的选项组），没有 `on_move` 时 ↩ / 空格才按下。
- `Segmented::new(id)` 都套一层 `Roving`（不 `picks`）：方向键只移焦点，↩ / 空格选。`RadioGroup::new(id)` 套 `Roving::picks`。设置页左侧的导航也是一组（`Roving::picks`）：↑ ↓ 直接换页。

## 滑杆（`Slider::keys`）

照 Base UI 的 Slider：`.keys(step, f)` 让滑杆进 Tab 顺序，按下也拿焦点；← ↓ 减一步、→ ↑ 加一步，Page Down / Page Up 十步，Home / End 到两端，值按整步取齐（`control::slider_step`），`f` 收新值；键盘焦点时滑块外面一圈 4pt 的 `ring/50`（`focus-visible:ring-4`，和悬停的光晕一样宽）。拖动照旧由外层元素接。不带 `.keys` 的滑杆不进 Tab 顺序（画板的透明度归画板那条线接）。

## 对话框（focus trap）

- `Dialog::keys(&DialogFocus, …)`：对话框打开时把焦点拿过来，画出来以后交给标了 `autofocus` 的控件，没有就给第一个控件（Base UI Dialog 的默认 `initialFocus`）；关上时还给原来的地方（期间别处拿走了就不还）。Tab / ⇧Tab 只在框里循环（`focus::trap`，用 vendor 补丁 0093 的 `Window::tab_stops`）。
- 确认框（`Confirm`）：危险操作（删除等）焦点先落在「取消」（Base UI AlertDialog 的默认：第一个可聚焦的元素），其他落在动作按钮上（`Button::autofocus`，和 Base UI 不同，理由见 SHADCN_AUDIT.md 的 Dialog 一节）。规则是 `focus::on_button`：焦点在按钮上时 ↩ 归那个按钮，不归对话框的默认动作；焦点不在按钮上时 ↩ 照 design-lane 的规定，危险操作是取消。

## 菜单（`Popover::keyboard`）

- 用键盘打开（触发按钮上按 ↩ / 空格，或 ↓）：焦点落在第一行；按 ↑ 打开，焦点落在最后一行（Base UI 的 `openOnArrowKeyDown`，`menu::arrows_open`；右键菜单没有触发器，不适用）；用鼠标打开：焦点在菜单上，按 ↓ 到第一行。正文或输入框有光标时，鼠标打开的菜单不抢焦点（编辑器里的按键照旧）。
- ↑ ↓ Home End 在可用的行之间走（跳过禁用行，到头绕回）；字母跳到下一个以它开头的行（0.5 秒内连着打算前缀，Base UI 的 `TYPEAHEAD_RESET_MS`）；PageUp / PageDown 不处理；↩ / 空格点当前行；Tab 不动。
- 子菜单：→ 打开（行要给 `MenuItem::opens`），焦点落在子菜单第一行；← 或 Esc 关子菜单、焦点回到那一行。
- Esc 关菜单（`keyboard` 的参数），焦点回到打开它的按钮。菜单是直接不画了，焦点掉在空处时窗口的 `on_focus_lost` 调 `focus::restore`，按记下的来处还回去。
- 鼠标按下就打开的触发按钮（行的「…」、显示、自动删除），再加 `on_click(focus::keyboard_click(…))` 接 ↩ / 空格。只在悬停时出现的按钮（行的「…」「+」）拿到键盘焦点时也显示出来。
- 已接入：文档「…」及页宽、下载子菜单，侧栏行菜单及下载子菜单、批量菜单、顶层文件夹和文件夹行菜单，面包屑「…」，回收站的行菜单和自动删除，文件夹页的显示菜单，编辑/阅读模式菜单。窗口的 Esc（`close_list_menus`）在键盘菜单持有焦点时让给菜单自己（`design::menu_has_focus`）。
- 斜杠菜单、@ 提及这类边打字边选的菜单不用它，焦点留在编辑器里，各自的 ↑ ↓ ↩ 照旧。

## 侧栏的树（`tree_keys.rs`）

- 照 WAI-ARIA 的 tree view 和 VS Code 的资源管理器：键盘在侧栏上（`Workspace::sidebar_keys`，即窗口自己的焦点）时，有一个光标行，键盘最后动过就画焦点环。
- ↑ ↓ 上下一行，Home / End 首尾，Page Up / Down 跳 10 行；→ 展开收着的文件夹，已展开就进它的第一行；← 收起展开的文件夹，否则回到上一级；↩ 打开（之后键盘在页面上），空格打开但键盘留在侧栏；F2 重命名；⇧F10 或菜单键打开这一行的菜单（键盘菜单）。
- 光标跟着数据走，不依赖画出来的行（侧栏只画看得见的那段）：移到看不见的行会把列表滚过去（`tree_reveal`）。
- F6 进侧栏时光标落在当前打开的页面或文件夹那一行（上次留下的优先）。置顶区不在光标的路线上。
- 行上的「…」「+」还在 Tab 顺序里，拿到键盘焦点时会显示出来。

## 文件夹页的卡片和列表（`page_keys.rs`）

- 照 WAI-ARIA 的 grid / listbox：一页的卡片（或列表的行）合起来是一个 Tab 停靠点，里面有一个光标项，键盘最后动过就画焦点环（`card_motion` 里画）。
- 网格：← → 前后一张（到行尾接下一行），↑ ↓ 上下一行同一列（下面没有就不动），Home / End 首尾，Page Up / Down 跳四行；列表：↑ ↓。↩ 或空格打开（批量管理时是勾选），F2 重命名，⇧F10 或菜单键打开它的菜单。
- 光标跟着条目列表走，不依赖画出来的卡片（页面只画看得见的行），移动时把那一行滚进来（`ScrollStrategy::Nearest`）。
- F6 进文件夹页时落在这里；点卡片不把焦点拿过来（和窗口分区一样，窗口自己的按键不变）。

## 主题页的卡片（`src/editor/topic/rows.rs`）

- Obsidian 仓库里页面正文下面的反向引用：光标在正文里时 F6 先进这里（再按 F6 去侧栏），⇧F6 或 Esc 回到正文的光标。
- 卡片和提及合起来是一个 Tab 停靠点（`Pane::focus`，不画在列表里，卡片滚出视野键盘也还在），里面有一个光标行，键盘最后动过就画焦点环：↑ ↓ 上下一行，Home / End 首尾，Page Up / Down 跳五行；卡片上 ↩ 就地编辑这一段，空格打开它所在的笔记并滚到那里（提及两个键都是打开；未链接的提及 ↩ 是问要不要加上链接，空格打开；「显示更早的」「提及」「未链接的提及」是展开；笔记名那行空格是折叠），← → 折叠、展开。
- 光标跟着行的身份走，不跟位置：别处改了笔记、上面多出卡片，它还在原来那张上。
- 点进卡片就在那一段里编辑，光标在点的地方，写进它所在的笔记；Esc 先收起菜单、查找，再回到这张卡片的光标，再 Esc 回正文。卡片滚出视野时键盘还在里面，一打字就滚回来（`Editor::hold_topic_row`）。⌘F 只查这一段。
- 筛选框打开时接住焦点：↑ ↓ 选，↩ 只看，⇧↩ 排除，Esc 先收起列表再关上。排序、选择同名笔记是键盘菜单（`Popover::keyboard`）。

## 今天的日记下面的日子（`src/editor/days.rs`）

- 光标在哪一天，就写在哪一天里；滚动不会换。点一下，或 ⌥PageUp / ⌥PageDown，到前一天、后一天；Esc 或 ⌘⇧Y 回到今天的正文。
- 光标所在的那一天滚出视野时键盘还在里面，一打字就滚回来（`Editor::hold_day_row`）。⌘F 只查这一天。

## 命令面板（`src/command_palette.rs`）

- ⌘P 打开，输入框接住键盘；↑ ↓ 选（到头绕回），↩ 执行，Esc 或点外面关上。关上时键盘回到原来的地方（开着文档时是正文），命令就在那里执行。

## 关系图（`src/graph.rs`）

- 打开时键盘在画布上：方向键移动，`+` `-` 缩放，`0` 全部显示，↩ 打开亮着的那一篇。Tab 往后走：查找框、范围、开关、缩放。查找框里 ↩ / ⇧↩ 到下一个、上一个，Esc 清空。

## 画板（`src/board/chrome/`）

- 画布本身是 Tab 停靠点，Tab 从画布往后走：主菜单、锁定、工具（一组 `ToggleGroup`，方向键直接换工具，焦点留在工具栏）、更多工具、属性面板（每组选项一个停靠点，方向键直接选；颜色色块、操作按钮各一个；不透明度滑块）。
- 更多工具、主菜单、右键菜单是键盘菜单；帮助和「清除画布」确认用 `Dialog::keys`，确认框是删除类，焦点先落在「取消」上（ad71d0c8）。
- 颜色选择器、端点选择器打开时接住按键（`key_context` 分别是 `ColorPicker`、`IconPicker`），关上时 `focus::took` 记的来处还回去。颜色选择器照上游 `keyboardNavHandlers.ts`：Tab 在分区间走，方向键在分区里走并直接选色，字母 / 数字热键照旧。
- 控件、菜单、对话框、选择器有焦点时，画板自己的 Esc、方向键、↩ 和字母键都让开（`keys.rs` 的谓词、字母键只在画布有焦点时处理）；控件上按 Esc 关掉打开的弹层，没有弹层就回到画布。

## 窗口分区（`regions.rs`）

- F6 / ⇧F6：侧栏 → 顶栏（文档页才有）→ 正文 → 侧栏，落在该区第一个控件上（侧栏是树的光标）；正文是文档时回到原来的光标。专注模式只剩正文。快捷键在设置里可以改（「焦点移到下一个 / 上一个区域」）。
- 侧栏或顶栏里按 Esc（没别的东西用它时）：回到文档的光标。
- 编辑器里只拿走 F6，Esc、Tab、Vim 的按键都还是编辑器的。
