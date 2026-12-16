CLANNAD 重制版 Switch NSP 制作包（nsp-kit）

在 Linux 或 WSL 中运行。prod.keys 必须用 Lockpick_RCM 从你自己的主机导出，切勿分享。

1) 精简 NSP（默认，推荐）：只含程序，几十 MB，不需要素材和 git：

    chmod +x make-nsp.sh make-data.sh hacbrewpack
    ./make-nsp.sh /你的/prod.keys            # → CLANNAD.nsp

   游戏数据放在 SD 卡 sdmc:/switch/clannad-remake/data/。以后更新只需重装这个小 NSP。

2) 准备 SD 卡数据（第一次，或数据版本变化时）：

    ./make-data.sh                           # → data/（约 4.8 GB，需要 git、python3）

   把 data/ 里的全部内容复制到 sdmc:/switch/clannad-remake/data/。

   以前用 --full 方式做过完整 NSP、手里还有 work/romfs 的话，不必重新打包：

    ./make-data.sh --update /旧kit/work/romfs   # 只补 text/ 里的字体等文件和 ASSETS_VERSION

   然后把那个 romfs 文件夹的全部内容复制到 sdmc:/switch/clannad-remake/data/。

3) 完整 NSP（旧方式，数据都在 NSP 里，约 5 GB）：

    ./make-nsp.sh --full /你的/prod.keys     # → CLANNAD-full.nsp

4) 装上后提示“无法启动软件。请在HOME菜单中再试一次”：

    ./make-nsp.sh --diag /你的/prod.keys     # → diag-nsp/ 里 T、U、A、B、C、D 六个小 NSP

   先检查 sys-patch 日志 sdmc:/config/sys-patch/log.ini 里 [ldr] noacidsigchk 是否 Patched
   （最常见原因：loader 没有 ACID 签名补丁）。然后全部安装，先启动 T。结果含义见
   diag-nsp/README.txt 和仓库 switch/README.md 的“NSP 无法启动”。

5) 用自己的启动 logo（可选；不给 --logo= 就用 kit 里程序生成的 logo，--no-logo 则不带 logo 段）：

    ./make-nsp.sh --logo=./logo /你的/prod.keys

   --logo=DIR 里的 DIR 是直接装着下面两个文件的文件夹，两个文件必须已经是规定规格：

       logo/
       ├── NintendoLogo.png    160x40、RGBA PNG
       └── StartupMovie.gif    256x80 GIF

   如果 logo 是从一个 zip 解压出来的，zip 里通常是「顶层文件夹/logo/两个文件」的层级，
   这时要把 --logo= 指向里面的 logo/ 文件夹（例如 --logo=./logo），不要指向 zip 的顶层
   文件夹，也不要指向 zip 文件本身。规格不对（尺寸、PNG 不是 RGBA 等）脚本会直接报错并
   说明原因，不会用 ffmpeg 把你的 logo 拉伸/缩放变形；请自己改到上面规格再打包。
   任天堂原版 logo 不在 kit 里、也不能随 kit 分发：只能用你从自己游戏里取出的文件，
   打出的 NSP 仅限自己的主机使用，不要把 logo 文件或 NSP 发给别人。

两种 NSP 标题 ID 相同，可以互相覆盖安装，存档保留。
生成的数据和完整 NSP 含原作素材，仅限自己的主机使用，不要分发。详见仓库 switch/README.md。
