# termimon

터미널에 사는 파트너 몬스터. 평소 쓰던 셸을 그대로 쓰는 동안 오른쪽 위에서 돌아다닙니다.

## 실행

[Rust](https://rustup.rs)가 필요합니다.

```sh
cargo install --git https://github.com/sypyeon/termimon
termimon
```

끝낼 때는 셸에서 `exit`를 입력합니다.

- vim, less 같은 전체 화면 프로그램을 쓰는 동안에는 숨습니다.
- 커서가 펫 자리까지 오면 비켜 줍니다.
- 창이 40칸보다 좁으면 나타나지 않습니다.

## 구조

termimon은 셸을 가상 터미널(PTY) 안에서 실행하고, 출력을 그대로 전달하면서 그 위에 펫을 그립니다.

| 파일 | 역할 |
| --- | --- |
| `src/main.rs` | 셸 실행, 키 입력과 출력 전달, 메인 루프 |
| `src/overlay.rs` | 펫을 그리고, 지울 때 가려진 글자를 복원 |
| `src/scanner.rs` | 출력이 글자나 제어 코드 중간에서 끊겼는지 판단 |
| `src/pet.rs` | 펫의 그림과 움직임 |

테스트는 `cargo test`로 실행합니다.

## 지원 환경

Linux, macOS, Windows 10 이상(Windows Terminal)이 목표입니다. Windows에서는 지금 `cmd.exe`가 실행됩니다.

## 계획

- [ ] 포켓몬 / 디지몬 선택 (`termimon -select`)
- [ ] 펫 켜고 끄기 (`termimon -pet on|off`)
- [ ] 게임과 커밋 기록으로 경험치, 친밀도 얻기
