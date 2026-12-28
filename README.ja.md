# Benterm

[English](README.md)

Claude Code と Codex を並べて動かすための、個人用の macOS のターミナルです。

- ペイン、タブ、ワークスペースを使えます。再起動しても元に戻ります。
- 各ペインに、エージェント（Claude Code、Codex、Antigravity、OpenCode、Pi）が作業中か、入力待ちか、終わったかを表示します。
- タブの下に、開いているワークスペースのエージェントがカードで並びます。ほかのワークスペースのエージェントは、入力待ちかエラーのあいだだけ、カードの列の端の `ほか N 件` に入ります。
- ウィンドウの左端に、使っているワークスペースが丸い印で並びます。どこかで入力待ちかエラーがあるあいだは、ウィンドウの縁に色の線が出ます。
- 進み具合を知らせるプログラム（OSC 7501 の `progress`）は、タブに何パーセントかを表示します。設定の `[ui]` に `crew_shelf = false` と書いてサイドバーにエージェントの一覧を出しているときは、その行にも表示し、id を付けて知らせた部分を行の下に並べます。
- エージェントは `benterm` コマンドで別のエージェントを起動し、作業を任せられます。再起動すると、タブに出していた子は元の親の子に戻ります。親には、再起動で止まった子が知らされます。
- タスクごとに、git のブランチ、worktree、ワークスペースを作れます。

## ビルド

macOS、Git、[rustup](https://rustup.rs) で入れた Rust 1.99 以上が要ります。

```sh
git clone https://github.com/ahirakawa/benterm.git
cd benterm
```

Xcode と Metal Toolchain を入れている場合は、次を実行します。

```sh
cargo xtask bundle
```

Command Line Tools（`xcode-select --install`）だけの場合は、次を実行します。

```sh
cargo xtask bundle --runtime-shaders
```

アプリは `target/release/Benterm.app` にでき、アドホック署名されます。ビルドした Mac で開くときは、警告は出ません。

## 入れ方

```sh
cp -R target/release/Benterm.app /Applications/
open /Applications/Benterm.app
/Applications/Benterm.app/Contents/MacOS/benterm setup install
```

`setup install` は、`~/.claude/settings.json` と `~/.codex/hooks.json`、Antigravity（`agy`）用の `~/.gemini/config/hooks.json` に hook を書き足します。hook があると、Benterm はエージェントの状態を早く知れます。あわせて、`~/.local/bin/benterm` からアプリへのリンクと、Claude Code と Codex 用の `benterm` スキルへのリンクを作ります。書く前に変更点を見せて確認を取り、変えるファイルの写しも残します。Codex は、`/hooks` で確認するまで新しい hook を動かしません。`benterm setup status` で設定を確かめられ、`benterm setup uninstall` で取り除けます。

## 最初のタスク

1. ペインで `cd` を使って git リポジトリのフォルダに移り、⌘⇧N で New Task を開きます。タスクがまだないときは、Progress（⌘⇧B）の New Task ボタンからも開けます。リポジトリでないフォルダのときは、Repository の欄の下にそう出ます。
2. Task に名前を書きます。名前の空白は、ブランチ名では `-` になります。
3. Role で、← → を使って Claude Code、Codex、Antigravity のどれかを選びます。ロールがなくても選べ、要るのは `PATH` にある `claude`、`codex`、`agy` のどれかだけです。`~/.config/benterm/roles` にロールを置くと、そのロールの指示が足され、フォームは最初のロールを選んだ状態で開きます。
4. Work にエージェントへの依頼を書き、⌘↩ を押します。

タスクには専用のブランチと worktree ができます。エージェントは新しいワークスペースで起動し、Work の文を最初のメッセージとして受け取ります。

## 更新

```sh
git pull
cargo xtask install
```

`cargo xtask install` はアプリをビルドし、/Applications の古いアプリと入れ替えます。`--runtime-shaders` を付けてビルドした場合は、ここでも付けます。Benterm を動かしたままでも実行できます。⌘Q で終了して開き直すと、新しい版になります。設定はアプリの中を指しているので、`setup install` をやり直す必要はありません。

## キー操作

| キー | 動き |
|---|---|
| ⌘D / ⌘⇧D | ペインを右 / 下に分割する |
| ⌘⌥ + 矢印 | その向きのペインに移る |
| ⌃⌘ + 矢印 | ペインの大きさを変える |
| ⌘⇧↩ | ペインを広げる |
| ⌃⌘= | タブのペインの大きさをそろえる |
| ⌘⇧T | 最後に閉じたペインかタブを開き直す |
| ⌘⇧B | 進捗ボード |
| ⌘⇧N | 新しいタスク |
| ⌘⇧F | 全部のペインの端末を、スクロールバックまで探す |
| ⌘/ | キーの一覧 |
| ⌘, | いまの設定を見る |
| エージェントの返答の一部を選んで ⌘C | 画面の折り返しの改行を除き、元の文のままコピーする |
| 報告の中で ↑ ↓、↩、⌘↩ | 選択肢を移る、選ぶ、答えを送る |

タブの名前の左とペインの見出し行の左端に出るアイコンで、Claude Code、Codex、Antigravity、シェル、それ以外のプログラムを見分けられます。アイコンは種類ごとの色の四角に記号を置いたもので、色は設定の `[colors.program]` で変えられます。各ペインの上端の見出し行には、ペインを右か下に分割するボタン、広げるボタン、閉じるボタンがあります。見出し行が狭くて4つが収まらないときは収まる分だけを出し、閉じるボタンは最後まで残します。見出し行の名前をつかんで同じタブのほかのペインの上に落とすと、ペインはそのペインの、ポインターにいちばん近い上下左右の側へ移ります。ドラッグ中は移る先の半分が色付きで示されます。設定の `[ui]` に `pane_header = false` と書くと、見出し行を消せます。ペインが 2 つ以上見えているときは、フォーカスのないペインを少し暗くして、キーが入るペインを見分けやすくします。暗さは `[ui]` の `unfocused_pane_dim` で 0（暗くしない）から 1 の間で変えられ、既定は 0.2 です。

タブにポインタを半秒ほど止めると、そのタブの中のペインの一覧が下に出ます。ペインが 1 つのタブでも出ます。一覧には、プログラム、作業ディレクトリ、エージェントの状態が並びます。行を押すと、そのタブに移り、そのペインにキーが入るようになります。一覧はキーボードのフォーカスを取りません。ポインタがタブと一覧から離れると消えます。

`benterm theme import FILE` は、Ghostty のテーマか iTerm2 の `.itermcolors` を読み、設定の `[palette]` と `[colors.terminal]` の形で出力します。出力は設定ファイルの同じ表と置き換えて使います。設定にない項目や読めない値は、標準エラーに名前を出して知らせます。

設定の `[keys]` に、キーとコマンドパレット（⌘K）に出るコマンドの名前を `"cmd-alt-d" = "Pane: Split Down"` のように書くと、そのキーでそのコマンドが動きます。`""` と書くと、そのキーの割り当てを外します。キーには `cmd`、`ctrl`、`alt` のどれかを付けます。修飾キーのない文字や Enter、Tab、Space、Backspace は端末への入力に使うので、割り当てた行は読めないキーの行と同じく飛ばし、窓の上のバーで知らせます。アプリが別のコマンドに割り当てているキーは設定のコマンドを動かし、そのことを窓の上のバーで知らせます。保存するとすぐに反映します。`benterm keys` で今の割り当てを一覧にできます。

## ファイル

- 設定は `~/.config/benterm/config.toml` にあります。どの項目も省略でき、全項目は `crates/benterm_config/examples/config.toml` にあります。
- セッション、スクロールバック、タスク、エージェントの履歴は `~/Library/Application Support/benterm` にあります。

コマンドの一覧は `benterm --help` で見られます。

## セキュリティ

Benterm が何を信頼しているかと、脆弱性の報告の仕方は [SECURITY.md](SECURITY.md)（英語）にあります。

## ライセンス

[Apache License, Version 2.0](LICENSE-APACHE) と [MIT license](LICENSE-MIT) のどちらか、好きなほうで使えます。
