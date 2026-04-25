use crate::error::{Error, Result};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Design {
    pub modules: Vec<Module>,
}

impl Design {
    pub fn module(&self, name: &str) -> Option<&Module> {
        self.modules.iter().find(|module| module.name == name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Module {
    pub name: String,
    pub signals: Vec<Signal>,
    pub processes: Vec<Process>,
    pub assertions: Vec<Assertion>,
}

impl Module {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            signals: Vec::new(),
            processes: Vec::new(),
            assertions: Vec::new(),
        }
    }

    pub fn signal(&self, name: &str) -> Option<&Signal> {
        self.signals.iter().find(|signal| signal.name == name)
    }

    pub fn signal_width(&self, name: &str) -> Result<usize> {
        self.signal(name)
            .map(|signal| signal.width)
            .ok_or_else(|| Error::UnknownSignal(name.to_string()))
    }

    pub fn upsert_signal(&mut self, signal: Signal) {
        if let Some(existing) = self
            .signals
            .iter_mut()
            .find(|existing| existing.name == signal.name)
        {
            if existing.kind == SignalKind::Wire && signal.kind != SignalKind::Wire {
                existing.kind = signal.kind;
            }
            existing.width = signal.width;
        } else {
            self.signals.push(signal);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signal {
    pub name: String,
    pub width: usize,
    pub kind: SignalKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignalKind {
    Input,
    Output,
    InOut,
    Wire,
    Reg,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Process {
    pub name: Option<String>,
    pub events: Vec<Event>,
    pub actions: Vec<Action>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Assign {
        target: String,
        value: Expr,
    },
    If {
        condition: Expr,
        then_actions: Vec<Action>,
        else_actions: Vec<Action>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assertion {
    pub name: Option<String>,
    pub clock: Vec<Event>,
    pub disable_iff: Option<Expr>,
    pub condition: Expr,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub edge: Edge,
    pub signal: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Pos,
    Neg,
    Any,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expr {
    Const {
        value: u128,
        width: usize,
    },
    Signal(String),
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
        width: usize,
    },
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
        width: usize,
    },
    Ite {
        condition: Box<Expr>,
        then_expr: Box<Expr>,
        else_expr: Box<Expr>,
        width: usize,
    },
    Resize {
        expr: Box<Expr>,
        width: usize,
    },
    Concat(Vec<Expr>),
}

impl Expr {
    pub fn zero(width: usize) -> Self {
        Self::Const { value: 0, width }
    }

    pub fn one(width: usize) -> Self {
        Self::Const { value: 1, width }
    }

    pub fn width(&self, module: &Module) -> Result<usize> {
        match self {
            Self::Const { width, .. }
            | Self::Unary { width, .. }
            | Self::Binary { width, .. }
            | Self::Ite { width, .. }
            | Self::Resize { width, .. } => Ok(*width),
            Self::Signal(name) => module.signal_width(name),
            Self::Concat(parts) => parts
                .iter()
                .try_fold(0usize, |acc, part| Ok(acc + part.width(module)?)),
        }
    }

    pub fn resize(self, width: usize, module: &Module) -> Result<Self> {
        if self.width(module)? == width {
            Ok(self)
        } else {
            Ok(Self::Resize {
                expr: Box::new(self),
                width,
            })
        }
    }

    pub fn boolize(self, module: &Module) -> Result<Self> {
        let width = self.width(module)?;
        if width == 1 {
            Ok(self)
        } else {
            Ok(Self::Binary {
                op: BinaryOp::Neq,
                left: Box::new(self),
                right: Box::new(Self::zero(width)),
                width: 1,
            })
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    LogicalNot,
    BitwiseNot,
    Neg,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    UDiv,
    UMod,
    LogicalAnd,
    LogicalOr,
    BitAnd,
    BitOr,
    BitXor,
    Eq,
    Neq,
    Ult,
    Ule,
    Ugt,
    Uge,
    Shl,
    LShr,
}
