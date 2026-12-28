# termimon

터미널에 사는 파트너 몬스터. 평소 쓰던 셸을 그대로 쓰는 동안 오른쪽 위에서 돌아다닙니다.

## 실행

[Rust](https://rustup.rs)가 필요합니다.

```sh
cargo install --git https://github.com/sypyeon/termimon
termimon
```

처음 실행하면 파트너를 고르는 화면이 나옵니다. 끝낼 때는 셸에서 `exit`를 입력합니다.

### 설정

```sh
termimon --settings
```

방향키로 고르면 켜져 있는 펫에 바로 반영됩니다. termimon 안에서는 `termimon`만 다시 입력해도 열립니다.

| 설정 | 고를 수 있는 것 |
| --- | --- |
| 나오는 곳 | 터미널, 데스크톱 중 한 곳 |
| 크기 | 작게, 보통, 크게 |
| 펫 | 보이기, 숨기기 |
| 자동 실행 (Linux, macOS) | 터미널을 열 때마다 저절로 시작하기 |
| 성장 속도 | 느림, 보통, 빠름 |

파트너 바꾸기, 진화, 도감, 게임도 여기서 열 수 있습니다.

자동 실행을 켜면 셸 설정 파일(`~/.zshrc`, `~/.bashrc`, macOS의 bash는 `~/.bash_profile`, fish는 `~/.config/fish/config.fish`)에 `# >>> termimon >>>`로 시작하는 부분을 추가하고, 끄면 그 부분만 지웁니다. 펫을 숨겼거나 termimon을 지웠으면 평소 셸이 그대로 열립니다.

### 옵션

| 짧게 | 길게 | 하는 일 |
| --- | --- | --- |
| `-s` | `--settings` | 설정 |
| `-ch` | `--select` | 파트너 고르기 |
| `-e` | `--evolve` | 진화하기 |
| `-d` | `--dex` | 도감 |
| `-g` | `--game` | 게임하기 |
| `-st` | `--status` | 레벨과 경험치 보기 |
| `-p on`, `-p off` | `--pet on`, `--pet off` | 펫 켜고 끄기 |
| `-h` | `--help` | 도움말 |

### 파트너 바꾸기

```sh
termimon --select
```

방향키로 고르고 Enter로 선택합니다. 글자를 입력하면 이름이나 번호로 검색하고, Tab으로 포켓몬, 디지몬, 친구를 오갑니다. **친구**는 termimon에만 있는 캐릭터이고 진화하지 않습니다. 이름은 한국어와 영어 모두 됩니다. termimon이 켜져 있으면 펫이 바로 바뀝니다. 글자로 그리는 터미널에서는 창을 키우면 그림도 커져서 더 또렷합니다.

### 진화

```sh
termimon --evolve
```

레벨이 되면 펫이 진화할 수 있다고 알려 줍니다. 저절로 진화하지는 않으니, 원할 때 위 명령이나 설정, 데스크톱 펫의 메뉴에서 진화시키면 됩니다. 갈 수 있는 모습이 여럿이면 하나를 고릅니다.

- **포켓몬**은 원작의 레벨에 진화합니다. 돌, 교환, 친밀도로 진화하는 포켓몬은 첫 진화가 Lv.20, 두 번째 진화가 Lv.36입니다.
- **디지몬**은 유년기Ⅱ Lv.5, 성장기 Lv.10, 성숙기와 아머체 Lv.20, 완전체 Lv.35, 궁극체 Lv.50, 초궁극체 Lv.65부터입니다. 같은 단계 안에서는 그 단계 레벨보다 5 높아야 합니다.
- 레벨은 그대로 이어집니다. 진화 전 모습도 도감에 남아서, 다시 데려와 다른 모습으로 진화시킬 수 있습니다.

### 도감

```sh
termimon --dex
```

경험치를 얻은 적 있는 몬스터를 레벨과 함께 보여 줍니다. Enter를 누르면 다시 파트너로 데려옵니다.

### 경험치 쌓기

| 활동 | 경험치 |
| --- | --- |
| 커밋 | 10 |
| 나에게 배정된 이슈 해결 | 100 |
| 내 PR 병합 | 50 |
| 변경 요청 없이 병합된 PR | 50 추가 |

하루에 300까지 쌓을 수 있고, 넘친 만큼은 사라집니다. 레벨과 오늘 쌓은 양은 이렇게 봅니다.

```sh
termimon --status
```

- 설정의 **성장 속도**로 경험치와 하루 한도를 함께 바꿉니다. 느림은 절반, 빠름은 3배입니다.
- 경험치는 그때의 파트너에게 쌓이며, 몬스터마다 따로 저장됩니다.
- 처음 실행하기 7일 전 활동부터 셉니다.

**커밋**은 설정 없이 바로 셉니다. 홈 폴더 안의 git 저장소를 찾아, 각 저장소의 `user.email`로 작성한 커밋을 셉니다. 푸시하지 않아도 되고, 병합 커밋은 빼며, amend나 rebase를 해도 두 번 세지 않습니다. 숨김 폴더와 `node_modules` 같은 폴더는 건너뜁니다. 커밋 정보는 외부로 보내지 않습니다.

**이슈와 PR**은 GitHub 토큰이 있을 때만 셉니다.

1. [Fine-grained token](https://github.com/settings/personal-access-tokens/new)을 만듭니다. 권한은 Issues와 Pull requests의 **Read-only**만 주면 됩니다.
2. 셸 설정 파일에 넣고 터미널을 새로 엽니다.
   ```sh
   export TERMIMON_GITHUB_TOKEN="github_pat_..."
   ```

토큰은 GitHub에만 보내고 저장하지 않습니다. 회사 저장소에 쓰려면 먼저 사내 정책을 확인하세요.

### 게임

```sh
termimon --game
```

| 게임 | 경험치 |
| --- | --- |
| 뱀 | 먹이 하나에 2 |
| 한글 타자, 영어 타자 (60초) | 맞힌 단어 하나에 2 |

위의 하루 한도 300에 함께 들어갑니다.

### 데스크톱 펫

설정에서 나오는 곳을 **데스크톱**으로 바꾸면 파트너가 화면 아래쪽을 걸어 다닙니다. 터미널을 닫아도 남아 있습니다. 껐거나 컴퓨터를 다시 켰을 때는 `termimon`을 실행하면 나옵니다.

| 조작 | 하는 일 |
| --- | --- |
| 끌기 | 펫 옮기기 |
| 왼쪽 클릭 | 레벨과 경험치 보기 |
| 오른쪽 클릭 | 메뉴: 파트너 바꾸기, 진화하기, 도감, 게임하기, 설정, 끝내기 |

- 커밋, 이슈, PR로 경험치를 얻으면 말풍선으로 알려 줍니다.
- 펫의 투명한 부분을 클릭하면 뒤에 있는 창이 눌립니다.
- 포켓몬은 움직이는 그림을 내려받아 씁니다. 디지몬은 서 있을 때와 걸을 때의 동작이 다릅니다.

### 동작

- vim, less 같은 전체 화면 프로그램을 쓰는 동안에는 숨습니다.
- 커서가 펫 자리까지 오면 비켜 줍니다.
- 창이 좁으면(약 40칸 미만) 나타나지 않습니다.
- 몬스터를 고를 때, 진화를 확인할 때, GitHub를 연결했을 때만 인터넷을 씁니다. 받은 목록과 그림은 사용자 캐시 폴더에 저장됩니다.

## 선명한 그림

이미지를 표시할 수 있는 터미널에서는 펫을 원본 도트 그림 그대로 보여 줘요. Kitty 방식이면 선택 화면과 도감도 그렇게 보여 줘요. 시작할 때 터미널에 물어보고 알아서 골라요.

- Kitty 방식: Kitty, Ghostty, WezTerm, Konsole
- Sixel 방식: iTerm2, 최신 Windows Terminal, xterm
- 그 밖의 터미널(macOS 기본 터미널 등)에서는 글자 블록으로 그려요.

직접 고르려면 `TERMIMON_GRAPHICS`를 `kitty`, `sixel`, `text` 중 하나로 정하고 시작하세요.

## 구조

termimon은 셸을 가상 터미널(PTY) 안에서 실행하고, 출력을 그대로 전달하면서 그 위에 펫을 그립니다.

| 파일 | 역할 |
| --- | --- |
| `src/main.rs` | 셸 실행, 키 입력과 출력 전달, 메인 루프 |
| `src/overlay.rs` | 펫을 그리고, 지울 때 가려진 글자를 복원 |
| `src/scanner.rs` | 출력이 글자나 제어 코드 중간에서 끊겼는지 판단 |
| `src/pet.rs` | 펫의 움직임 |
| `src/desktop/` | 데스크톱 펫의 창, 움직임, 말풍선과 메뉴 |
| `src/sprite.rs` | 그림을 줄이고 터미널 문자로 표시 |
| `src/monsters.rs` | 몬스터 목록과 그림 내려받기 |
| `src/gallery.rs` | `--select` 선택 화면 |
| `src/commits.rs` | 로컬 저장소에서 내 커밋 찾기 |
| `src/github.rs` | GitHub에서 해결한 이슈와 병합된 PR 찾기 |
| `src/friends.rs`, `assets/friends/` | termimon에만 있는 캐릭터 |
| `src/evolution.rs` | 무엇으로, 몇 레벨에 진화하는지 |
| `src/growth.rs` | 경험치, 레벨, 하루 한도 |
| `src/games/` | 뱀, 타자 게임 |
| `src/screen.rs` | 전체 화면을 쓰는 기능들의 공통 부분 |
| `src/random.rs` | 난수 |
| `src/partner.rs` | 고른 파트너 저장 |
| `src/startup.rs` | 셸 설정 파일에 자동 실행 넣고 빼기 |
| `src/settings.rs` | 설정 저장과 `--settings` 화면 |

테스트는 `cargo test`로 실행합니다.

브랜치는 둘로 나눕니다. `main`은 확인이 끝난 버전이고, 새 기능은 먼저 `develop`에 들어갑니다.

레벨을 마음대로 바꾸며 시험하려면 개발 모드를 넣어 설치합니다. 설정에 **개발 모드**가 생깁니다. 모드를 꺼도 바꾼 레벨은 그대로입니다.

```sh
cargo install --git https://github.com/sypyeon/termimon --branch develop --features developer
```

## 지원 환경

Linux, macOS, Windows 10 이상(Windows Terminal)이 목표입니다. Windows에서는 지금 `cmd.exe`가 실행됩니다.

## 계획

- [x] 포켓몬 / 디지몬 선택 (`termimon --select`)
- [x] 나오는 곳, 크기, 펫 켜고 끄기 (`termimon --settings`)
- [x] 커밋, 이슈, PR로 경험치 얻기
- [x] 게임으로 경험치 얻기
- [x] 진화 (`termimon --evolve`)

## 데이터 출처

- 포켓몬: [PokeAPI](https://pokeapi.co), 808번부터의 터미널 아이콘은 [PokéSprite v2](https://github.com/darknesspwnsu/pokesprite-v2)
- 디지몬: [digimon-up-sprites](https://github.com/sypyeon/digimon-up-sprites) ([원본](https://github.com/dannyphang/digimon-up-sprites))
- 말풍선 글꼴: [갈무리](https://quiple.dev/galmuri) ([SIL Open Font License](assets/Galmuri-OFL.md))

비공식 팬 프로젝트입니다. 포켓몬과 디지몬의 이름과 그림에 대한 권리는 각 권리자에게 있으며, 이 저장소에는 그 그림을 넣지 않고 실행할 때 내려받습니다.
