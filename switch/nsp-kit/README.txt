CLANNAD 重制版 Switch NSP 制作包（nsp-kit）

在 Linux 或 WSL 中运行。prod.keys 必须用 Lockpick_RCM 从你自己的主机导出，切勿分享。

1) 精简 NSP（默认，推荐）：只含程序，几十 MB，不需要素材和 git：

    chmod +x make-nsp.sh make-data.sh hacbrewpack
    ./make-nsp.sh /你的/prod.keys            # → CLANNAD.nsp

2) 在电脑上准备 Git、Python 3 和 FFmpeg，在工具包目录执行：

    bash make-data.sh
    python3 prepare-original.py "/你的/CLANNAD原版游戏目录" original

   将 data/ 和 original/ 复制到 SD 卡的 switch/clannad-remake/，保留两个子目录。
   更新版本时用同版本的工具包重新生成 data/。保留玩家自己的 original/。

   游玩《智代 After》还需要：把其原版目录复制到 SD 卡的 switch/clannad-remake/original-tomoyo/，
   并在电脑上运行（Switch 内没有 FFmpeg）：

       python3 prepare-original.py --tomoyo-opening "/你的/智代 After 原版目录" tomoyo-opening

   再把生成的 tomoyo-opening/ 复制到 SD 卡的 switch/clannad-remake/tomoyo-opening/。

3) 完整 NSP（内置重制版数据，玩家的 original/ 仍从 SD 卡读取）：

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
original/ 含玩家的原版素材，仅限自己的主机使用，不要分发。详见仓库 switch/README.md。
