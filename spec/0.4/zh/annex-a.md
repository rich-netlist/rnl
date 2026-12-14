## 附录 A 关键字签名（规范性）

本附录由标准词表 `rnl-words-0.4.json` 生成（5.3）；两者不一致时是勘误。它列出每个关键字收什么、给什么；含义见最后一栏所指的节。

- **对象槽位**按标准写法的次序列出，带槽位名（可以写成角色，5.3）和收什么：*one*：单个对象；收到集合时，对每个成员各做一次（5.2.1），只有 PRIORITY 收到带 GROUP 的集合时作用于分组本身（14.8）；*set*：集合；为这个槽位散写的几个对象合成一个集合（5.2.1）；*any*：一个对象，或一个集合，按关键字规定的方式使用（对 DISTANCE，集合分别代表它的每一个成员，14.5）；*shape*：一个点，或一组点（图元的两种写法，9.2.5）；*body*：花括号里的语句，封装（5.4）；*definition*：定义：`$` 名字、绑定了定义的 `%` 名字，或匿名定义（5.6、6.6）。吸收的输入是严格的，封装的输入是容错的（5.4、7.3）。
- **种类**是种类名（`instance`、`terminal`、`pin`、`net`、`point`、`wire`、`usage`、`bundle`、`text`、`annotation`、`label`）或：*any*，任何对象；*level*，单独的 `#`：本层；*owner*，单独的 `?`：在符号体里是用这个符号画出的对象，在普通定义的体里是正在展开的用例（9.4）；*position*，对象的子对象 `::position`（它的原点）；*locatable*，有位置的对象：元件、叠画、引脚、有引脚的端子、点、文字、用中心写的图元的中心、按自身的点算的用例；传给它的集合分别代表它的每一个成员（14.1）；*orientable*，有朝向的对象：元件、叠画、有符号的用例；*constraint*，约束关键字产生的对象；*set*，集合，写成名字；在 ASSERT-TOPOLOGY 里也可以是直接写出的 `{…}` 项（15.4）；*empty node*，单独的 `&`：没有网络；由种类为 `net` 的角色和 WIRE 的网络槽位接收，在别处当作空的网络集合（6.3）。
- **参数**标了*位置 1*、*位置 2*的可以按位置写，按这个次序；其余只能写名字（4.2）。`priority` 的取值总是 `"disabled"`、`"low"`、`"normal"`、`"high"`；不写时用记录头的优先级，只是 AS、ATTACH 从记录头只取 `"disabled"`（14.8）。
- **结果**：语句给出的对象（5.5），以及它的事实怎样覆盖（5.8）。没写覆盖方式的，事实累加。
- 没有注明的，关键字可以写在层的任何记录里；注明*也可写在符号体里*的，还可以写在 DEFINE-SYMBOL 的体里。

### A.1 记录

`@RNL(…) {…}` 把它的语句提交到本层（5.4）。记录头的字段（2.8），都写名字：

| 字段 | 取值 | 默认值 | 影响解释 |
|---|---|---|---|
| `type` | `"authored"`、`"generated"`、`"header"`、`"comment"` | `"authored"` | 是 |
| `scope` | 字符串 | — | 是 |
| `priority` | `"disabled"`、`"low"`、`"normal"`、`"high"` | `"normal"` | 是 |
| `author` | 字符串 | — | 否 |
| `hash` | 字符串 | — | 否 |
| `numbering` | 字符串 | — | 是 |
| `circuit` | 字符串 | — | 是 |
| `modified` | 字符串 | — | 否 |
| `language` | `"spice"`、`"spectre"` | — | 是 |
| `text` | 字符串 | — | 否 |
| `anchor` | 字符串 | — | 否 |
| `id` | 字符串 | — | 否 |
| `by` | 字符串 | — | 否 |
| `time` | 字符串 | — | 否 |
| `status` | `"open"`、`"resolved"` | `"open"` | 否 |
| `reply` | 字符串 | — | 否 |
| `layer` | 字符串 | — | 否 |

### A.2 头段记录与包

| 关键字 | 对象槽位 | 参数 | 结果 | 节 |
|---|---|---|---|---|
| `@VERSION`（只在头段记录里） | — | `version`（位置 1；必需） | — | 16.1 |
| `@PACKAGE`（只在包文件的头段记录里） | — | `name`（必需），`version`（必需） | — | 2.7 |
| `@USE-PACKAGE`（也可写在头段记录里） | `body`：body，可省 | `name`（必需），`version`，`path` | — | 16.2 |
| `@ALIAS`（只在头段记录里） | — | `alias`（位置 1；必需），`original`（位置 2；必需），`definition` | — | 16.5 |
| `@USE-ALIASES`（只在头段记录里） | — | `name`（必需），`version`，`path` | — | 16.5 |
| `@DEVICE`（只在头段记录里） | — | `name`，`model`，`terminals`（数组），`type`（字符串）；`name`、`model` 至少写一个；`terminals`、`type` 至少写一个 | — | 6.12 |

### A.3 定义

| 关键字 | 对象槽位 | 参数 | 结果 | 节 |
|---|---|---|---|---|
| `@DEFINE-SYMBOL`（也可写在符号体里） | `body`：body | `box`（数组） | 定义（符号） | 9.2 |
| `@DEFINE-STYLE` | `extends`：body（样式） | 样式属性（9.3） | 定义（样式） | 9.3 |
| `@DEFINE` | `body`：body | `roles`（必需；数组），`parameters`（数组） | 定义（普通定义） | 9.4 |

### A.4 符号内容与图元

| 关键字 | 对象槽位 | 参数 | 结果 | 节 |
|---|---|---|---|---|
| `@PIN`（只在符号体里） | `position`：one（point） | `terminal`（端子，或非空的端子数组；可省），`label`，`direction`（`"right"`、`"up"`、`"left"`、`"down"`） | 新的引脚 | 9.2.4 |
| `@LINE`（也可写在符号体里） | `points`：set（point、pin、terminal） | `arrow`（`"none"`、`"start"`、`"end"`、`"both"`；默认 `"none"`），`fill`（`"none"`、`"linecolor"`、`"fillcolor"`；默认 `"none"`），line 组的样式属性 | 符号里的一个图元；写在场景里时是新的标注（13.4） | 9.2.5 |
| `@RECTANGLE`（也可写在符号体里） | `points`：shape（point、pin、terminal） | `width`（数），`height`（数），`fill`（`"none"`、`"linecolor"`、`"fillcolor"`；默认 `"none"`），area 组的样式属性；`width`、`height` 同时写或都不写 | 符号里的一个图元；写在场景里时是新的标注（13.4） | 9.2.5 |
| `@CIRCLE`（也可写在符号体里） | `points`：shape（point、pin、terminal） | `radius`（数），`fill`（`"none"`、`"linecolor"`、`"fillcolor"`；默认 `"none"`），area 组的样式属性 | 符号里的一个图元；写在场景里时是新的标注（13.4） | 9.2.5 |
| `@ELLIPSE`（也可写在符号体里） | `points`：shape（point、pin、terminal） | `width`（数），`height`（数），`fill`（`"none"`、`"linecolor"`、`"fillcolor"`；默认 `"none"`），area 组的样式属性；`width`、`height` 同时写或都不写 | 符号里的一个图元；写在场景里时是新的标注（13.4） | 9.2.5 |
| `@ARC`（也可写在符号体里） | `points`：set（point、pin、terminal） | `arrow`（`"none"`、`"start"`、`"end"`、`"both"`；默认 `"none"`），`fill`（`"none"`、`"linecolor"`、`"fillcolor"`；默认 `"none"`），line 组的样式属性 | 符号里的一个图元；写在场景里时是新的标注（13.4） | 9.2.5 |
| `@BEZIER`（也可写在符号体里） | `points`：set（point、pin、terminal） | `arrow`（`"none"`、`"start"`、`"end"`、`"both"`；默认 `"none"`），`fill`（`"none"`、`"linecolor"`、`"fillcolor"`；默认 `"none"`），line 组的样式属性 | 符号里的一个图元；写在场景里时是新的标注（13.4） | 9.2.5 |
| `@ANNOTATION` | `at`：one（locatable）；`source`：one（符号、普通定义或用例），写在最后 | `rotate`（数，逆时针度数；默认 `0`），`mirror`（布尔；默认 `false`），样式属性，以及作为 `source` 的符号或普通定义的参数，按名字写（9.4） | 新的标注 | 13.5 |
| `@TEXT`（也可写在符号体里） | `attach`：one（point、instance、usage、bundle、pin、terminal、wire、annotation、net、`?`） | `text`（位置 1；必需），`key`，`dx`（数），`dy`（数），`halign`（`"start"`、`"middle"`、`"end"`；默认 `"start"`），`valign`（`"baseline"`、`"top"`、`"middle"`、`"bottom"`；默认 `"baseline"`），`rotate`（数，逆时针度数；默认 `0`），`fix_rotate`（布尔；默认 `false`），`upright`（布尔；默认 `true`），text 组的样式属性 | 新的文字；写了 `key` 时是附着对象的子对象；按键覆盖（键：附着对象和 key，写了 key 时） | 13.3 |

### A.5 放置与外观

| 关键字 | 对象槽位 | 参数 | 结果 | 节 |
|---|---|---|---|---|
| `@PLACE`（也可写在符号体里） | `target`：one（instance、usage、bundle、point、text、`::position`） | `x`（位置 1；数），`y`（位置 2；数），`priority`；`x`、`y` 至少写一个 | 输入的对象；几何事实（键：对象和轴） | 11.1 |
| `@ORIENT`（也可写在符号体里） | `target`：one（instance、usage、bundle、pin） | `code`（位置 1；必需；`"R0"`、`"R90"`、`"R180"`、`"R270"`、`"MX"`、`"MY"`、`"MXR90"`、`"MYR90"`，或前四个对应的词 `"left"`、`"down"`、`"right"`、`"up"`；或它们的非空数组），`priority` | 输入的对象；几何事实（键：对象或引脚） | 11.2 |
| `@LAYER` | `target`：one（instance、usage、bundle、wire、annotation、text） | `layer`（位置 1；必需；`"bottom"`、`"middle"`、`"top"`） | 输入的对象；按键覆盖（键：对象） | 11.6 |
| `@SET-SYMBOL`（也可写在符号体里） | `target`：one（instance、usage、bundle、`#`）；`symbol`：definition（符号） | `terminals`（端子名数组，或配对数组） | 输入的对象；外观队列 | 11.3 |
| `@SET-STYLE` | `target`：one（instance、usage、bundle、wire、annotation、text）；`style`：definition（样式） | — | 输入的对象；外观队列 | 11.3 |

### A.6 筛选

| 关键字 | 对象槽位 | 参数 | 结果 | 节 |
|---|---|---|---|---|
| `@SELECT-INSTANCE` | `scope`：any（`#`、任何对象） | `name`，`model`，`type`，`terminals`（整数），`symbol`（字符串：`$` 名字，可带 `*`），`drawn`（布尔），`role`，`recursive`（布尔；默认 `false`） | 新的集合，成员是元件 | 10.1 |
| `@SELECT-TERMINAL` | `scope`：any（`#`、任何对象） | `name`，`model`，`type`，`terminal`（端子），`net`，`current`（`"in"`、`"out"`、`"unspecified"`），`role`，`recursive`（布尔；默认 `false`） | 新的集合，成员是端子 | 10.1 |
| `@SELECT-PIN` | `scope`：any（`#`、任何对象） | `name`，`model`，`type`，`terminal`（端子），`net`，`wired`（布尔），`role`，`recursive`（布尔；默认 `false`） | 新的集合，成员是引脚 | 10.1 |
| `@SELECT-NET` | `scope`：any（`#`、任何对象） | `name`，`port`（布尔），`wired`（布尔），`global`（布尔），`role`，`recursive`（布尔；默认 `false`） | 新的集合，成员是网络 | 10.1 |
| `@SELECT-WIRE` | `scope`：any（`#`、任何对象） | `net`，`bus`（布尔），`role`，`recursive`（布尔；默认 `false`） | 新的集合，成员是导线 | 10.1 |
| `@SELECT-LABEL` | `scope`：any（`#`、任何对象） | `key`，`role`，`recursive`（布尔；默认 `false`） | 新的集合，成员是标签 | 10.1 |
| `@SELECT-ANNOTATION` | `scope`：any（`#`、任何对象） | `role`，`recursive`（布尔；默认 `false`） | 新的集合，成员是标注 | 10.1 |
| `@SELECT-USAGE` | `scope`：any（`#`、任何对象）；`definition`：definition（普通定义），可省 | `symbol`（字符串：`$` 名字，可带 `*`），`drawn`（布尔），`recursive`（布尔；默认 `false`） | 新的集合，成员是用例 | 10.1 |
| `@SELECT-ANCESTOR-USAGE` | `scope`：any（任何对象）；`definition`：definition（普通定义） | `recursive`（布尔；默认 `false`） | 新的集合，成员是用例 | 10.1 |

### A.7 套用

| 关键字 | 对象槽位 | 参数 | 结果 | 节 |
|---|---|---|---|---|
| `@AS`（也可写在符号体里） | 定义的各角色，然后是定义（`definition`，写在最后） | 定义的参数（按参数表的次序按位置写，或写名字；9.4），`priority` | 新的用例 | 9.4 |
| `@ATTACH`（也可写在符号体里） | 定义，然后是它的各角色（`definition`，写在最前） | 定义的参数（按参数表的次序按位置写，或写名字；9.4），`priority` | 新的用例 | 9.4 |

### A.8 导线

| 关键字 | 对象槽位 | 参数 | 结果 | 节 |
|---|---|---|---|---|
| `@WIRE` | `net`：any（net，或空节点）；`points`：set（point、pin；端子代表它的引脚，5.2.4） | `mode`（`"auto"`、`"straight"`、`"horizontal-vertical"`、`"vertical-horizontal"`、`"manhattan"`、`"manhattan45"`；默认 `"auto"`），wire 组的样式属性 | 新的导线；收到导线时改写它，按键覆盖（键：这根导线） | 13.1 |
| `@ROUTE-NET` | `net`：one（net） | `mode`（`"auto"`、`"straight"`、`"horizontal-vertical"`、`"vertical-horizontal"`、`"manhattan"`、`"manhattan45"`；默认 `"auto"`），wire 组的样式属性，`priority` | 新的布线 | 13.7 |
| `@ROUTE-OBJECT` | `objects`：set（任何对象） | `mode`（同 ROUTE-NET），wire 组的样式属性，`priority` | 输入的对象 | 13.7 |
| `@UNROUTE-NET` | `net`：one（net） | `priority` | 输入的对象 | 13.7 |
| `@UNROUTE-OBJECT` | `objects`：set（任何对象） | `priority` | 输入的对象 | 13.7 |

### A.9 集合、分组与叠画

| 关键字 | 对象槽位 | 参数 | 结果 | 节 |
|---|---|---|---|---|
| `@BUNDLE` | `members`：set（instance） | — | 新的叠画 | 11.8 |
| `@GROUP` | `members`：set（任何对象） | `spacing_x`（整数），`spacing_y`（整数） | 输入的对象 | 11.5 |
| `@ADD-TO` | `items`：any（任何对象）；`target`：any（set） | — | 目标集合 | 5.2.2 |
| `@REMOVE-FROM` | `items`：any（任何对象）；`target`：any（set） | — | 目标集合 | 5.2.2 |
| `@UNION` | `sets`：set（任何对象） | — | 新的集合 | 5.2.2 |

### A.10 约束与优先级

| 关键字 | 对象槽位 | 参数 | 结果 | 节 |
|---|---|---|---|---|
| `@ALIGN` | `members`：set（locatable） | `axis`（位置 1；必需；`"x"`、`"y"`），`priority` | 新的约束；几何事实 | 14.2 |
| `@ORDER` | `members`：set（locatable） | `direction`（位置 1；必需；`"left-to-right"`、`"right-to-left"`、`"bottom-to-top"`、`"top-to-bottom"`），`priority` | 新的约束；几何事实 | 14.3 |
| `@DISTRIBUTE` | `members`：set（locatable） | `direction`（位置 1；必需；`"left-to-right"`、`"right-to-left"`、`"bottom-to-top"`、`"top-to-bottom"`），`priority` | 新的约束；几何事实 | 14.4 |
| `@DISTANCE` | `from`：any（locatable）；`to`：any（locatable） | `direction`（位置 1；必需；`"left-to-right"`、`"right-to-left"`、`"bottom-to-top"`、`"top-to-bottom"`），`min`（数），`max`（数），`exact`（数），`priority`；`min`、`max`、`exact` 至少写一个；`exact` 不与 `min` 同写；`exact` 不与 `max` 同写 | 新的约束；几何事实 | 14.5 |
| `@ORIENT-RELATION` | `from`：one（orientable，或 pin）；`to`：one（orientable，或 pin，与 `from` 同） | `relation`（位置 1；必需；ORIENT 的八个码，不收那几个方向词；或它们的非空数组），`priority` | 新的约束；几何事实 | 14.9 |
| `@TABLE` | `rows`：set（locatable；嵌套的集合是表格的列表） | `transpose`（布尔；默认 `false`），`priority` | 新的约束；几何事实 | 14.11 |
| `@SOLVER-CONFIG`（不带 `language` 的头段记录、包文件的头段记录以及层） | — | 求解器的命名参数：数、字符串、真假值以及它们的数组；`spacing_x`、`spacing_y`（整数）和 `junction`（字符串：`$` 名字；在层记录里也可以是这一层的 `%` 名字；或空字符串）由本标准点名；其余键归求解器 | 无对象；求解器的设置 | 14.10 |
| `@PRIORITY` | `target`：one（constraint、usage、set） | `priority`（位置 1；必需） | 输入的对象；按键覆盖（键：对象） | 14.8 |

### A.11 电气语义

| 关键字 | 对象槽位 | 参数 | 结果 | 节 |
|---|---|---|---|---|
| `@CURRENT` | `terminal`：one（terminal） | `direction`（位置 1；必需；`"in"`、`"out"`、`"unspecified"`） | 输入的对象；按键覆盖（键：端子） | 15.2 |
| `@ASSERT-INSTANCE` | `members`：set（instance） | SELECT-INSTANCE 除 `role` 和 `recursive` 以外的条件，`has`（属性名数组），`same`（属性名数组），`different`（属性名数组），`message` | 无对象；一次检查 | 15.3 |
| `@ASSERT-TERMINAL` | `members`：set（terminal） | SELECT-TERMINAL 除 `role` 和 `recursive` 以外的条件，`same`，`different`，`message` | 无对象；一次检查 | 15.3 |
| `@ASSERT-NET` | `members`：set（net） | SELECT-NET 除 `role` 和 `recursive` 以外的条件，`same`，`different`，`message` | 无对象；一次检查 | 15.3 |
| `@ASSERT-USAGE` | `members`：set（usage）；`definition`：definition（普通定义），可省 | `symbol`，`drawn`（布尔），`same`，`different`（数组；仅 `"definition"`），`message` | 无对象；一次检查 | 15.3 |
| `@ASSERT-IN` | `members`：set（任何对象）；`set`：any（set） | `message` | 无对象；一次检查 | 15.3 |
| `@ASSERT-TOPOLOGY` | `members`：set（instance、bundle、usage、set） | `topology`（位置 1；必需；`"series"`、`"parallel"`、`"star"`、`"loop"`），`exclude`（由类型和端子组成的配对的数组），`message` | 无对象；一次检查 | 15.4 |

### A.12 其他标准词

- 种类：`instance`、`terminal`、`pin`、`net`、`point`、`wire`、`usage`、`bundle`、`text`、`annotation`、`label`（5.3、9.4）。
- `::` 后面的子对象：`position`、`net`（6.5）。
- `${…}` 读的属性：`name`、`value`、`model`、`type`、`net`、`x`、`y`（13.6）。
- 真假值：`true`、`false`（3.7）。

样式属性（9.3）：

| 属性 | 类型和取值 | 默认值 |
|---|---|---|
| `linecolor` | 颜色 | — |
| `linestyle` | `"solid"`、`"dashed"`、`"dotted"`、`"dash-dot"`、`"double"`、`"bold"`、`"none"` | `"solid"` |
| `linewidth` | 数 | `0` |
| `cap` | `"butt"`、`"round"`、`"square"` | — |
| `join` | `"miter"`、`"round"`、`"bevel"` | — |
| `fillcolor` | 颜色 | — |
| `textcolor` | 颜色 | — |
| `size` | 数 | — |
| `font` | 字符串 | — |
| `bold` | 布尔 | — |
| `italic` | 布尔 | — |
| `arrowsize` | 数 | — |
| `textvisible` | 布尔 | `true` |

关键字可以当参数收的样式属性（9.2.5）：*line*：`linecolor`、`linestyle`、`linewidth`、`cap`、`join`、`fillcolor`、`arrowsize`；*area*：`linecolor`、`linestyle`、`linewidth`、`cap`、`join`、`fillcolor`；*wire*：`linecolor`、`linestyle`、`linewidth`、`cap`、`join`；*text*：`textcolor`、`size`、`font`、`bold`、`italic`、`textvisible`。
