# Switch 移植额外改动记录（fork: 610414625-web/CLANNAD-remake, branch: switch_platform）

本分支在 MuRongxin/CLANNAD-remake 的 `switch_platform`（3299c50）之上追加了以下与 Switch 有关的改动：

## 编译修复（上游 CI 在 12-14 之后一直失败的原因）

| commit | 内容 |
| --- | --- |
| `43f58b2` | `switch/patches/getrandom-0.4.patch`：getrandom 0.4.3 的 horizon cfg 判定（`all(target_os="horizon", target_arch="arm")`）放开为 `target_os="horizon"`；`prepare-crates.sh` / `cargo-config.toml` 支持同时 patch 0.3 与 0.4 两个版本（`getrandom_04 = { package = "getrandom", path = ... }`）。 |
| `8184560` | `switch/patches/libc.patch`：horizon 的 libc 补上 zip 9.9 需要的 `O_DIRECTORY` / `O_NOFOLLOW` / `AT_SYMLINK_NOFOLLOW` 常量。 |

## 画面偏暗修复（sRGB 输出）

Switch 的 GLES/EGL 交换链格式是非 sRGB（`Rgba8Unorm`），上游同步时丢掉了旧 niceboat0 移植里的手动 sRGB 编码补丁，导致把线性光直接当 sRGB 显示 → 整体变暗。

| commit | 内容 |
| --- | --- |
| `7be9bde` | 恢复旧移植的 sRGB 工作：`src/srgb_output.wgsl`（`linear_to_srgb`/`srgb_to_linear`/`display_from_linear`/`linear_from_display` + `ENCODE_SRGB` 常量）；`src/render.rs` 增加 `prefer_srgb_swapchain`/`manual_srgb_encode`/`display_clear`/`color_shader`，非 sRGB 表面时清屏色、文字（glyphon `ColorMode::Web`）、场景着色器都走手动编码；`src/render/frost.wgsl` + `frost.rs` 同步适配（模糊在编码/解码间转换）；`src/scene.wgsl` 把原 `fragment_main` 改成普通函数 `fragment_linear`，外层 `fragment_main` 调 `display_from_linear(fragment_linear(in))`。 |
| `8c33e88` | 修上一条的 WGSL 错误：`fragment_linear` 不能带 `@fragment`/`@location(0)`（entry point 不能被调用）。 |

## 「仅日文」模式残留日文

1. **字幕卡**：`native-captions.json` 的 54 个字幕卡走 `@db` 引用 `text20.dbs`，FV 民间汉化没有收录 → 用 `switch/extra/fv-dbs/` 工具生成 dbs 时把被引用的这类行的 ja 用官方中文兜底。
2. `f40f2be`：`src/ui.rs` 里硬编码的三张结局白屏字幕卡 `FGMS32/33/34`（俺たちは登り始める。/ 長い、/ 長い、長い坂道を。）的日文文本改成与中文一致；`src/fonts.rs` 字体预览例句的日文 `「この学校は、好きですか」` 改成 `「你喜欢这所学校吗」`。

## 相关文件

- `switch/extra/fv-dbs/`：把官方中文版 `dat/textXX.dbs` 的 ja 字段替换为 FV 民间汉化的工具（需自备原版文件与汉化文本，不含任何数据）。
- 其余 `switch/` 下内容与上游一致。
