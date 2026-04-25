use crate::error::{Error, Result};
use crate::ir;
use giputils::bitvec::BitVec;
use giputils::hash::GHashMap;
use logicrs::fol::{Sort, Term, op};
use std::collections::HashMap;

pub fn module_to_btor(module: &ir::Module) -> Result<btor::Btor> {
    Emitter::new(module).emit()
}

struct Emitter<'a> {
    module: &'a ir::Module,
    terms: HashMap<String, Term>,
}

impl<'a> Emitter<'a> {
    fn new(module: &'a ir::Module) -> Self {
        Self {
            module,
            terms: HashMap::new(),
        }
    }

    fn emit(mut self) -> Result<btor::Btor> {
        let mut input = Vec::new();
        let mut latch = Vec::new();
        let init = GHashMap::new();
        let mut next = GHashMap::new();
        let mut bad = Vec::new();
        let constraint = Vec::new();
        let symbols = GHashMap::new();
        let mut prop_label = Vec::new();

        for signal in &self.module.signals {
            if signal.width == 0 {
                return Err(Error::width(format!(
                    "signal `{}` has width 0",
                    signal.name
                )));
            }
            let term = Term::new_var(Sort::Bv(signal.width));
            match signal.kind {
                ir::SignalKind::Input | ir::SignalKind::InOut => input.push(term.clone()),
                ir::SignalKind::Reg => latch.push(term.clone()),
                ir::SignalKind::Output | ir::SignalKind::Wire => {}
            }
            self.terms.insert(signal.name.clone(), term);
        }

        let mut next_by_name = HashMap::new();
        for signal in self
            .module
            .signals
            .iter()
            .filter(|signal| signal.kind == ir::SignalKind::Reg)
        {
            let current = self
                .terms
                .get(&signal.name)
                .ok_or_else(|| Error::UnknownSignal(signal.name.clone()))?;
            next_by_name.insert(signal.name.clone(), current.clone());
        }

        let guard = Term::bool_const(true);
        for process in &self.module.processes {
            self.emit_actions(&process.actions, &guard, &mut next_by_name)?;
        }

        for signal in self
            .module
            .signals
            .iter()
            .filter(|signal| signal.kind == ir::SignalKind::Reg)
        {
            let state = self
                .terms
                .get(&signal.name)
                .ok_or_else(|| Error::UnknownSignal(signal.name.clone()))?
                .clone();
            let value = next_by_name
                .remove(&signal.name)
                .ok_or_else(|| Error::UnknownSignal(signal.name.clone()))?;
            next.insert(state, value);
        }

        for assertion in &self.module.assertions {
            let condition = self.boolize_term(self.emit_expr(&assertion.condition)?)?;
            let mut fail = !condition;
            if let Some(disable_iff) = &assertion.disable_iff {
                let disable_iff = self.boolize_term(self.emit_expr(disable_iff)?)?;
                fail = !disable_iff & fail;
            }
            bad.push(fail);
            prop_label.push(assertion.name.clone().unwrap_or_default());
        }

        Ok(btor::Btor {
            input,
            latch,
            init,
            next,
            bad,
            constraint,
            symbols,
            prop_label,
        })
    }

    fn emit_actions(
        &self,
        actions: &[ir::Action],
        guard: &Term,
        next_by_name: &mut HashMap<String, Term>,
    ) -> Result<()> {
        for action in actions {
            match action {
                ir::Action::Assign { target, value } => {
                    let signal = self
                        .module
                        .signal(target)
                        .ok_or_else(|| Error::UnknownSignal(target.clone()))?;
                    if signal.kind != ir::SignalKind::Reg {
                        return Err(Error::unsupported(format!(
                            "procedural assignment to non-register `{target}`"
                        )));
                    }
                    let value = resize_term(self.emit_expr(value)?, signal.width)?;
                    let previous = next_by_name
                        .get(target)
                        .ok_or_else(|| Error::UnknownSignal(target.clone()))?;
                    let guarded = self.boolize_term(guard.clone())?.ite(&value, previous);
                    next_by_name.insert(target.clone(), guarded);
                }
                ir::Action::If {
                    condition,
                    then_actions,
                    else_actions,
                } => {
                    let condition = self.boolize_term(self.emit_expr(condition)?)?;
                    let then_guard = guard & &condition;
                    let else_guard = guard & !condition;
                    self.emit_actions(then_actions, &then_guard, next_by_name)?;
                    self.emit_actions(else_actions, &else_guard, next_by_name)?;
                }
            }
        }
        Ok(())
    }

    fn emit_expr(&self, expr: &ir::Expr) -> Result<Term> {
        match expr {
            ir::Expr::Const { value, width } => {
                Ok(Term::bv_const(bitvec_from_u128(*width, *value)))
            }
            ir::Expr::Signal(name) => self
                .terms
                .get(name)
                .cloned()
                .ok_or_else(|| Error::UnknownSignal(name.clone())),
            ir::Expr::Unary { op, expr, width } => {
                let expr = self.emit_expr(expr)?;
                let expr = match op {
                    ir::UnaryOp::LogicalNot => !self.boolize_term(expr)?,
                    ir::UnaryOp::BitwiseNot => !resize_term(expr, *width)?,
                    ir::UnaryOp::Neg => -resize_term(expr, *width)?,
                };
                resize_term(expr, *width)
            }
            ir::Expr::Binary {
                op,
                left,
                right,
                width,
            } => {
                let left = self.emit_expr(left)?;
                let right = self.emit_expr(right)?;
                let term = match op {
                    ir::BinaryOp::Add => left + right,
                    ir::BinaryOp::Sub => left - right,
                    ir::BinaryOp::Mul => Term::new_op(op::Mul, [&left, &right]),
                    ir::BinaryOp::UDiv => Term::new_op(op::Udiv, [&left, &right]),
                    ir::BinaryOp::UMod => Term::new_op(op::Urem, [&left, &right]),
                    ir::BinaryOp::LogicalAnd => {
                        self.boolize_term(left)? & self.boolize_term(right)?
                    }
                    ir::BinaryOp::LogicalOr => {
                        self.boolize_term(left)? | self.boolize_term(right)?
                    }
                    ir::BinaryOp::BitAnd => left & right,
                    ir::BinaryOp::BitOr => left | right,
                    ir::BinaryOp::BitXor => left ^ right,
                    ir::BinaryOp::Eq => left.teq(&right),
                    ir::BinaryOp::Neq => left.tneq(&right),
                    ir::BinaryOp::Ult => Term::new_op(op::Ult, [&left, &right]),
                    ir::BinaryOp::Ule => !Term::new_op(op::Ult, [&right, &left]),
                    ir::BinaryOp::Ugt => Term::new_op(op::Ult, [&right, &left]),
                    ir::BinaryOp::Uge => !Term::new_op(op::Ult, [&left, &right]),
                    ir::BinaryOp::Shl => Term::new_op(op::Sll, [&left, &right]),
                    ir::BinaryOp::LShr => Term::new_op(op::Srl, [&left, &right]),
                };
                resize_term(term, *width)
            }
            ir::Expr::Ite {
                condition,
                then_expr,
                else_expr,
                width,
            } => {
                let condition = self.boolize_term(self.emit_expr(condition)?)?;
                let then_expr = resize_term(self.emit_expr(then_expr)?, *width)?;
                let else_expr = resize_term(self.emit_expr(else_expr)?, *width)?;
                Ok(condition.ite(&then_expr, &else_expr))
            }
            ir::Expr::Resize { expr, width } => resize_term(self.emit_expr(expr)?, *width),
            ir::Expr::Concat(parts) => {
                let mut parts = parts.iter();
                let Some(first) = parts.next() else {
                    return Err(Error::width("empty concatenation".to_string()));
                };
                let mut acc = self.emit_expr(first)?;
                for part in parts {
                    acc = acc.concat(self.emit_expr(part)?);
                }
                Ok(acc)
            }
        }
    }

    fn boolize_term(&self, term: Term) -> Result<Term> {
        if term.is_bool() {
            Ok(term)
        } else {
            Ok(term.tneq(term.mk_bv_const_zero()))
        }
    }
}

fn resize_term(term: Term, width: usize) -> Result<Term> {
    if width == 0 {
        return Err(Error::width("cannot resize to width 0"));
    }
    let current = term.bv_len();
    if current == width {
        Ok(term)
    } else if current < width {
        let extension = Term::bv_const(BitVec::zero(width - current));
        Ok(extension.concat(term))
    } else {
        Ok(term.slice(0, width - 1))
    }
}

fn bitvec_from_u128(width: usize, value: u128) -> BitVec {
    let mut bits = BitVec::zero(width);
    let limit = width.min(u128::BITS as usize);
    for index in 0..limit {
        if ((value >> index) & 1) == 1 {
            bits.set(index, true);
        }
    }
    bits
}
