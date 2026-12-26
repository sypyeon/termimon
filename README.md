# termimon

터미널에 사는 파트너 몬스터. 평소 쓰던 셸을 그대로 쓰는 동안 오른쪽 위에서 돌아다닙니다.

## 실행

[Rust](https://rustup.rs)가 필요합니다.

```sh
cargo install --git https://github.com/sypyeon/termimon
termimon
```

처음 실행하면 파트너를 고르는 화면이 나옵니다. 끝낼 때는 셸에서 `exit`를 입력합니다.

### 파트너 바꾸기

```sh
termimon -select
```

방향키로 고르고 Enter로 선택합니다. 글자를 입력하면 이름이나 번호로 검색하고, Tab으로 포켓몬과 디지몬을 오갑니다. 디지몬 이름은 영어입니다. termimon이 켜져 있으면 펫이 바로 바뀝니다.

### 펫 켜고 끄기

```sh
termimon -pet off
termimon -pet on
```

켜져 있는 termimon에 바로 반영되고, 다음에 실행할 때도 유지됩니다.

### 동작

- vim, less 같은 전체 화면 프로그램을 쓰는 동안에는 숨습니다.
- 커서가 펫 자리까지 오면 비켜 줍니다.
- 창이 좁으면(약 40칸 미만) 나타나지 않습니다.
- 고를 때만 인터넷을 씁니다. 받은 목록과 그림은 사용자 캐시 폴더에 저장됩니다.

## 구조

termimon은 셸을 가상 터미널(PTY) 안에서 실행하고, 출력을 그대로 전달하면서 그 위에 펫을 그립니다.

| 파일 | 역할 |
| --- | --- |
| `src/main.rs` | 셸 실행, 키 입력과 출력 전달, 메인 루프 |
| `src/overlay.rs` | 펫을 그리고, 지울 때 가려진 글자를 복원 |
| `src/scanner.rs` | 출력이 글자나 제어 코드 중간에서 끊겼는지 판단 |
| `src/pet.rs` | 펫의 움직임 |
| `src/sprite.rs` | 그림을 줄이고 터미널 문자로 표시 |
| `src/monsters.rs` | 몬스터 목록과 그림 내려받기 |
| `src/gallery.rs` | `-select` 선택 화면 |
| `src/partner.rs` | 고른 파트너와 펫 켜짐 여부 저장 |

테스트는 `cargo test`로 실행합니다.

## 지원 환경

Linux, macOS, Windows 10 이상(Windows Terminal)이 목표입니다. Windows에서는 지금 `cmd.exe`가 실행됩니다.

## 계획

- [x] 포켓몬 / 디지몬 선택 (`termimon -select`)
- [x] 펫 켜고 끄기 (`termimon -pet on|off`)
- [ ] 게임과 커밋 기록으로 경험치, 친밀도 얻기

## 데이터 출처

- 포켓몬: [PokeAPI](https://pokeapi.co)
- 디지몬: [Digi-API](https://digi-api.com)

비공식 팬 프로젝트입니다. 포켓몬과 디지몬의 이름과 그림에 대한 권리는 각 권리자에게 있으며, 이 저장소에는 그림을 넣지 않고 실행할 때 내려받습니다.
