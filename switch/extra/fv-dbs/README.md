# FV 民间汉化 dbs 生成工具（Switch 移植额外用途）

把官方中文版 `dat/text00..20.dbs` 里每一行的 **ja 字段** 换成 FV 民间汉化（旧 2.2.0 移植里用的 `japanese.json`），
这样游戏「仅日文」模式显示的就是民间汉化文本，「仅中文」仍为官方中文。

> 本目录只包含脚本，不包含任何游戏文本或译文数据。请使用你自己合法持有的原版游戏与汉化文本。

## 用法

```
python make_fv_dbs.py --dbs <官方中文版>/dat --assets <本仓库>/assets --fv japanese.json --out out_dir
```

把 `out_dir/text00..20.dbs` 覆盖到 Switch SD 卡的 `sdmc:/switch/clannad-remake/original/dat/`，重启游戏生效。

## 说明

- `japanese.json` 结构：`{"messages": {"<节点id>": {"text": "..."}}, "choices": {"<数字>": "..."}}`
- 匹配规则：
  1. `assets/story/opening.json` 里每个节点的 `text: "@db:<编号>"` 建立 节点id→编号 映射，再用节点 id 去查 FV 译文
     （覆盖 id 非纯数字的节点，如 `hill.question`）；
  2. 其余按 FV key 的数字后缀、以及 FV `choices` 按数字兜底；
  3. 被剧本/演出/字幕/时间线资源引用、但 FV 没有条目的行，ja 用官方中文（zh）兜底，避免「仅日文」模式露出日文。
- 编码：`dbs_tool.py` 实现了 Siglus DBS 的解码/重编码（LZSS 只出字面量流，文件会略大于原版，引擎可正常读取）。
