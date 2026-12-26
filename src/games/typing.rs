//! Typing: as many words as possible in a minute.

use std::time::Duration;

use crossterm::event::KeyCode;

use super::Game;
use crate::random::Random;
use crate::screen::text;
use crate::sprite::push;

const TIME: Duration = Duration::from_secs(60);
const EXP_PER_WORD: u64 = 2;
/// Words shown ahead, including the current one.
const AHEAD: usize = 4;

const KOREAN: &str = "가방 거북이 고양이 구름 기차 나무 낙엽 노트북 다람쥐 단풍 \
    달력 도서관 돌고래 두루미 라면 리본 마우스 모니터 모험 무지개 바다 바람 버그 변수 \
    별자리 병아리 복숭아 비행기 사과 산책 상수 서랍 선물 소나기 수박 시계 아침 안경 \
    알고리즘 약속 여행 연필 오솔길 우산 우주 은하수 의자 이슬비 인터넷 자전거 저녁 \
    정류장 지우개 창문 책상 친구 커피 컴퓨터 코드 키보드 터미널 토끼 파도 편지 포인터 \
    피아노 하늘 함수 항구 해바라기 호랑이 휴식";
const ENGLISH: &str = "array binary branch buffer cache cargo char class client clone \
    closure cloud commit compile const cursor debug deploy docker enum error fetch filter \
    float function git graph hash header heap import index input integer iterator kernel \
    lambda library linux loop macro main match memory merge method module mutex network \
    object option output package parser patch pointer process prompt python queue random \
    rebase return rust schema script server shell socket stack static string struct switch \
    syntax terminal test thread token trait tuple type update vector while";

pub struct Typing {
    title: &'static str,
    words: Vec<&'static str>,
    /// The current word and the ones after it.
    coming: Vec<&'static str>,
    typed: String,
    right: u64,
    wrong: u64,
    /// Whether the last word was right, to show it.
    last: Option<bool>,
    /// Starts counting down with the first key.
    started: bool,
    left: Duration,
    random: Random,
}

impl Typing {
    pub fn korean(random: Random) -> Self {
        Self::new("한글 타자", KOREAN, random)
    }

    pub fn english(random: Random) -> Self {
        Self::new("영어 타자", ENGLISH, random)
    }

    fn new(title: &'static str, words: &'static str, random: Random) -> Self {
        let mut typing = Typing {
            title,
            words: words.split_whitespace().collect(),
            coming: vec![],
            typed: String::new(),
            right: 0,
            wrong: 0,
            last: None,
            started: false,
            left: TIME,
            random,
        };
        typing.refill();
        typing
    }

    fn refill(&mut self) {
        while self.coming.len() < AHEAD {
            let word = self.words[self.random.below(self.words.len())];
            if !self.coming.contains(&word) {
                self.coming.push(word);
            }
        }
    }

    fn submit(&mut self) {
        if self.typed.is_empty() {
            return;
        }
        let right = self.typed == self.coming.remove(0);
        if right {
            self.right += 1;
        } else {
            self.wrong += 1;
        }
        self.last = Some(right);
        self.typed.clear();
        self.refill();
    }
}

impl Game for Typing {
    fn key(&mut self, key: KeyCode) {
        self.started = true;
        match key {
            KeyCode::Enter | KeyCode::Char(' ') => self.submit(),
            KeyCode::Char(c) => self.typed.push(c),
            KeyCode::Backspace => {
                self.typed.pop();
            }
            _ => {}
        }
    }

    fn advance(&mut self, elapsed: Duration) {
        if self.started {
            self.left = self.left.saturating_sub(elapsed);
        }
    }

    fn over(&self) -> bool {
        self.left.is_zero()
    }

    fn exp(&self) -> u64 {
        self.right * EXP_PER_WORD
    }

    fn summary(&self) -> String {
        let total = self.right + self.wrong;
        let accuracy = (self.right * 100).checked_div(total).unwrap_or(0);
        format!("맞힌 단어 {}개, 정확도 {accuracy}%", self.right)
    }

    fn needs(&self) -> (u16, u16) {
        (11, 48)
    }

    fn render(&self, (_, cols): (u16, u16), out: &mut Vec<u8>) {
        let left = (cols - self.needs().1) / 2;
        let seconds = self.left.as_secs_f32().ceil();
        let status = format!("{}  남은 시간 {seconds}초  맞힘 {}", self.title, self.right);
        text(out, (0, left), &status, cols);
        push(out, format_args!("\x1b[1m"));
        text(out, (3, left), self.coming[0], cols);
        push(out, format_args!("\x1b[m\x1b[2m"));
        text(out, (4, left), &self.coming[1..].join("  "), cols - left);
        push(out, format_args!("\x1b[m"));
        match self.last {
            Some(true) => text(out, (8, left), "\u{2713} 맞았어요", cols),
            Some(false) => text(out, (8, left), "\u{2717} 틀렸어요", cols),
            None => text(out, (8, left), "첫 글자를 누르면 시작해요", cols),
        }
        text(out, (10, left), "Enter나 Space로 입력  Esc 그만하기", cols);
        // Last, so the cursor stays where Korean input is being composed.
        text(out, (6, left), &format!("> {}", self.typed), cols - left);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enter(t: &mut Typing, word: &str, submit: KeyCode) {
        word.chars().for_each(|c| t.key(KeyCode::Char(c)));
        t.key(submit);
    }

    #[test]
    fn right_words_earn_and_wrong_ones_do_not() {
        let mut t = Typing::korean(Random::new(1));
        let (word, next) = (t.coming[0], t.coming[1]);
        enter(&mut t, word, KeyCode::Enter);
        assert_eq!(t.coming[0], next);
        enter(&mut t, next, KeyCode::Char(' '));
        enter(&mut t, "틀림", KeyCode::Enter);
        assert_eq!((t.right, t.wrong, t.exp()), (2, 1, 4));
        assert_eq!(t.summary(), "맞힌 단어 2개, 정확도 66%");
    }

    #[test]
    fn empty_input_is_not_a_mistake() {
        let mut t = Typing::english(Random::new(1));
        t.key(KeyCode::Enter);
        t.key(KeyCode::Char('x'));
        t.key(KeyCode::Backspace);
        t.key(KeyCode::Enter);
        assert_eq!((t.right, t.wrong), (0, 0));
        assert_eq!(t.summary(), "맞힌 단어 0개, 정확도 0%");
    }

    #[test]
    fn time_starts_with_the_first_key() {
        let mut t = Typing::english(Random::new(1));
        t.advance(TIME * 2);
        assert!(!t.over());
        t.key(KeyCode::Char('a'));
        t.advance(TIME / 2);
        assert!(!t.over());
        t.advance(TIME / 2);
        assert!(t.over());
    }

    #[test]
    fn upcoming_words_never_repeat() {
        let mut t = Typing::korean(Random::new(3));
        for _ in 0..300 {
            let mut words = t.coming.clone();
            words.sort();
            words.dedup();
            assert_eq!(words.len(), AHEAD);
            enter(&mut t, "x", KeyCode::Enter);
        }
    }
}
