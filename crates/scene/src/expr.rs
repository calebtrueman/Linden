//! Formulas such as `Vector2(g.px - g.w * g.ax, 0)`, one per side of a vector.
use crate::core::{Error, Result};

#[derive(Clone, Debug, PartialEq)]
pub enum Expr<T> {
    Num(f32),
    Read(T),
    Neg(Box<Expr<T>>),
    Two(Op, Box<Expr<T>>, Box<Expr<T>>),
    Clamp(Box<[Expr<T>; 3]>),
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Min,
    Max,
    /// The larger of a number and its opposite; the second one is not looked at.
    Abs,
}

impl<T> Expr<T> {
    pub fn value(&self, read: &impl Fn(&T) -> f32) -> f32 {
        match self {
            Expr::Num(n) => *n,
            Expr::Read(t) => read(t),
            Expr::Neg(a) => -a.value(read),
            Expr::Two(op, a, b) => {
                let x = a.value(read);
                match op {
                    Op::Abs => x.abs(),
                    Op::Add => x + b.value(read),
                    Op::Sub => x - b.value(read),
                    Op::Mul => x * b.value(read),
                    Op::Div => x / b.value(read),
                    Op::Min => x.min(b.value(read)),
                    Op::Max => x.max(b.value(read)),
                }
            }
            Expr::Clamp(v) => {
                let (x, low, high) = (v[0].value(read), v[1].value(read), v[2].value(read));
                x.max(low).min(high)
            }
        }
    }
}

struct Parser<'a, T> {
    s: &'a [u8],
    at: usize,
    name: &'a dyn Fn(&str) -> Option<Expr<T>>,
}

/// The sides of the vector that the text describes, or one number. `name` says what a word stands for.
pub fn parse<T>(s: &str, name: &dyn Fn(&str) -> Option<Expr<T>>) -> Result<Vec<Expr<T>>> {
    let mut p = Parser { s: s.as_bytes(), at: 0, name };
    let start = p.at;
    let out = match p.word() {
        Some("Vector2" | "Vector3") => p.args()?,
        _ => {
            p.at = start;
            vec![p.sum()?]
        }
    };
    p.space();
    if p.at < p.s.len() {
        return Err(p.wrong());
    }
    Ok(out)
}

impl<'a, T> Parser<'a, T> {
    fn wrong(&self) -> Error {
        Error::new(format!("Formula: {} at {}", String::from_utf8_lossy(self.s), self.at))
    }
    fn space(&mut self) {
        while self.s.get(self.at) == Some(&b' ') {
            self.at += 1;
        }
    }
    fn eat(&mut self, c: u8) -> bool {
        self.space();
        let yes = self.s.get(self.at) == Some(&c);
        self.at += yes as usize;
        yes
    }
    fn word(&mut self) -> Option<&'a str> {
        self.space();
        let from = self.at;
        if !self.s.get(from)?.is_ascii_alphabetic() {
            return None;
        }
        while self.s.get(self.at).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'.') {
            self.at += 1;
        }
        std::str::from_utf8(&self.s[from..self.at]).ok()
    }
    fn args(&mut self) -> Result<Vec<Expr<T>>> {
        if !self.eat(b'(') {
            return Err(self.wrong());
        }
        let mut v = vec![self.sum()?];
        while self.eat(b',') {
            v.push(self.sum()?);
        }
        if self.eat(b')') {
            Ok(v)
        } else {
            Err(self.wrong())
        }
    }
    fn sum(&mut self) -> Result<Expr<T>> {
        let mut a = self.product()?;
        loop {
            let op = if self.eat(b'+') {
                Op::Add
            } else if self.eat(b'-') {
                Op::Sub
            } else {
                return Ok(a);
            };
            a = Expr::Two(op, Box::new(a), Box::new(self.product()?));
        }
    }
    fn product(&mut self) -> Result<Expr<T>> {
        let mut a = self.atom()?;
        loop {
            let op = if self.eat(b'*') {
                Op::Mul
            } else if self.eat(b'/') {
                Op::Div
            } else {
                return Ok(a);
            };
            a = Expr::Two(op, Box::new(a), Box::new(self.atom()?));
        }
    }
    fn atom(&mut self) -> Result<Expr<T>> {
        if self.eat(b'-') {
            return Ok(Expr::Neg(Box::new(self.atom()?)));
        }
        if self.eat(b'(') {
            let e = self.sum()?;
            return if self.eat(b')') { Ok(e) } else { Err(self.wrong()) };
        }
        if let Some(w) = self.word() {
            if self.s.get(self.at) != Some(&b'(') {
                return (self.name)(w).ok_or_else(|| self.wrong());
            }
            let mut v = self.args()?.into_iter();
            return match (w, v.len(), v.next(), v.next(), v.next()) {
                ("Min", 2, Some(a), Some(b), _) => Ok(Expr::Two(Op::Min, Box::new(a), Box::new(b))),
                ("Max", 2, Some(a), Some(b), _) => Ok(Expr::Two(Op::Max, Box::new(a), Box::new(b))),
                ("Abs", 1, Some(a), ..) => Ok(Expr::Two(Op::Abs, Box::new(a), Box::new(Expr::Num(0.0)))),
                ("Clamp", 3, Some(a), Some(b), Some(c)) => Ok(Expr::Clamp(Box::new([a, b, c]))),
                _ => Err(self.wrong()),
            };
        }
        let from = self.at;
        while self.s.get(self.at).is_some_and(|c| c.is_ascii_digit() || *c == b'.') {
            self.at += 1;
        }
        let n = std::str::from_utf8(&self.s[from..self.at]).ok().and_then(|s| s.parse().ok());
        n.map(Expr::Num).ok_or_else(|| self.wrong())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn eval(s: &str) -> Vec<f32> {
        let name = |w: &str| match w {
            "g.px" => Some(Expr::Read(10.0f32)),
            "g.w" => Some(Expr::Read(4.0)),
            "r" => Some(Expr::Num(2.0)),
            _ => None,
        };
        parse(s, &name).unwrap().iter().map(|e| e.value(&|t| *t)).collect()
    }
    #[test]
    fn formulas_of_the_shell() {
        assert_eq!(eval("Vector2(g.px - g.w * 0.5, g.px + 1)"), [8.0, 11.0]);
        assert_eq!(eval("Vector3(-g.px, Max(g.w - 1, 0), 0)"), [-10.0, 3.0, 0.0]);
        assert_eq!(eval("1 - Clamp(100 - 90 + -g.w, 0, 3) / 6"), [0.5]);
        assert_eq!(eval("Max(0, 1 - Abs(g.w - g.px + g.w / 2) / r)"), [0.0]);
        assert_eq!(eval("(2 + (6 - 2) * g.w) / r"), [9.0]);
        assert_eq!(eval("10 - 4 - 3"), [3.0]);
    }
    #[test]
    fn nonsense_is_refused() {
        for s in ["", "g.nope", "1 +", "Min(1)", "Vector2(1, 2", "1 2", "Foo(1)"] {
            assert!(parse::<f32>(s, &|_| None).is_err(), "{s}");
        }
    }
}
