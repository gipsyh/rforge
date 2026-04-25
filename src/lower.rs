use crate::emit::module_to_btor;
use crate::error::{Error, Result};
use crate::ir;
use rslang::{
    AssertionKind, BinaryOp as SvBinaryOp, DataType, Edge as SvEdge, EventControl, Expr as SvExpr,
    FloatingKind, Module as SvModule, PortDirection, PredefinedIntegerKind, ProcedureBlock,
    ScalarKind, Stmt, TypeRange, UnaryOp as SvUnaryOp,
};
use std::path::Path;

pub fn lower_file(path: impl AsRef<Path>, top: &str) -> Result<ir::Module> {
    let design = rslang::parse_file(path)?;
    let design = lower_design(&design)?;
    design
        .module(top)
        .cloned()
        .ok_or_else(|| Error::MissingTop(top.to_string()))
}

pub fn synthesize_file(path: impl AsRef<Path>, top: &str) -> Result<btor::Btor> {
    let module = lower_file(path, top)?;
    module_to_btor(&module)
}

pub fn lower_design(design: &rslang::Design) -> Result<ir::Design> {
    let mut modules = Vec::new();
    for module in &design.modules {
        modules.push(lower_module(module)?);
    }
    Ok(ir::Design { modules })
}

pub fn lower_module(module: &SvModule) -> Result<ir::Module> {
    let mut lowered = ir::Module::new(module.name.clone());

    for port in &module.ports {
        lowered.upsert_signal(ir::Signal {
            name: port.name.clone(),
            width: data_type_width(&port.ty)?,
            kind: match port.direction {
                PortDirection::In => ir::SignalKind::Input,
                PortDirection::Out => ir::SignalKind::Output,
                PortDirection::InOut | PortDirection::Ref => ir::SignalKind::InOut,
                PortDirection::Unknown(_) => ir::SignalKind::Wire,
            },
        });
    }

    for net in &module.nets {
        lowered.upsert_signal(ir::Signal {
            name: net.name.clone(),
            width: data_type_width(&net.ty)?,
            kind: ir::SignalKind::Wire,
        });
    }

    for variable in &module.variables {
        lowered.upsert_signal(ir::Signal {
            name: variable.name.clone(),
            width: data_type_width(&variable.ty)?,
            kind: ir::SignalKind::Reg,
        });
    }

    let mut assertions = Vec::new();
    for (index, procedure) in module.procedures.iter().enumerate() {
        collect_assertions(&procedure.body, &lowered, &mut assertions)?;
        if let Some(process) = lower_process(index, procedure, &lowered)? {
            lowered.processes.push(process);
        }
    }
    lowered.assertions = assertions;

    Ok(lowered)
}

fn lower_process(
    index: usize,
    procedure: &ProcedureBlock,
    module: &ir::Module,
) -> Result<Option<ir::Process>> {
    let (events, body) = match &procedure.body {
        Stmt::Timed { event, stmt, .. } => (lower_events(event)?, stmt.as_ref()),
        body => (Vec::new(), body),
    };
    let actions = lower_actions(body, module)?;
    if actions.is_empty() {
        Ok(None)
    } else {
        Ok(Some(ir::Process {
            name: Some(format!("proc_{index}")),
            events,
            actions,
        }))
    }
}

fn collect_assertions(
    stmt: &Stmt,
    module: &ir::Module,
    assertions: &mut Vec<ir::Assertion>,
) -> Result<()> {
    match stmt {
        Stmt::Assert {
            kind,
            condition,
            action,
            ..
        } => {
            if matches!(kind, AssertionKind::Assert) {
                let index = assertions.len();
                assertions.push(ir::Assertion {
                    name: Some(format!("assert_{index}")),
                    clock: Vec::new(),
                    disable_iff: None,
                    condition: lower_expr(condition, module)?.boolize(module)?,
                });
            }
            if let Some(action) = action {
                collect_assertions(action, module, assertions)?;
            }
        }
        Stmt::ConcurrentAssert {
            kind,
            clock,
            disable_iff,
            condition,
            action,
            ..
        } => {
            if matches!(kind, AssertionKind::Assert) {
                let index = assertions.len();
                assertions.push(ir::Assertion {
                    name: Some(format!("assert_{index}")),
                    clock: clock
                        .as_ref()
                        .map(lower_events)
                        .transpose()?
                        .unwrap_or_default(),
                    disable_iff: disable_iff
                        .as_ref()
                        .map(|expr| lower_expr(expr, module)?.boolize(module))
                        .transpose()?,
                    condition: lower_expr(condition, module)?.boolize(module)?,
                });
            }
            if let Some(action) = action {
                collect_assertions(action, module, assertions)?;
            }
        }
        Stmt::Block { statements, .. } => {
            for statement in statements {
                collect_assertions(statement, module, assertions)?;
            }
        }
        Stmt::Timed { stmt, .. } => collect_assertions(stmt, module, assertions)?,
        Stmt::If {
            then_branch,
            else_branch,
            ..
        } => {
            collect_assertions(then_branch, module, assertions)?;
            if let Some(else_branch) = else_branch {
                collect_assertions(else_branch, module, assertions)?;
            }
        }
        Stmt::Empty { .. } | Stmt::Assign { .. } | Stmt::Expr { .. } | Stmt::Unknown { .. } => {}
    }
    Ok(())
}

fn lower_actions(stmt: &Stmt, module: &ir::Module) -> Result<Vec<ir::Action>> {
    match stmt {
        Stmt::Empty { .. } => Ok(Vec::new()),
        Stmt::Block { statements, .. } => {
            let mut actions = Vec::new();
            for statement in statements {
                actions.extend(lower_actions(statement, module)?);
            }
            Ok(actions)
        }
        Stmt::Timed { stmt, .. } => lower_actions(stmt, module),
        Stmt::If {
            conditions,
            then_branch,
            else_branch,
            ..
        } => {
            let condition = lower_condition(conditions, module)?;
            Ok(vec![ir::Action::If {
                condition,
                then_actions: lower_actions(then_branch, module)?,
                else_actions: else_branch
                    .as_ref()
                    .map(|branch| lower_actions(branch, module))
                    .transpose()?
                    .unwrap_or_default(),
            }])
        }
        Stmt::Assign {
            left,
            right,
            nonblocking: _,
            ..
        } => lower_assignment(left, right, module),
        Stmt::Expr { expr, .. } => match expr {
            SvExpr::Assignment { left, right, .. } => lower_assignment(left, right, module),
            _ => Ok(Vec::new()),
        },
        Stmt::Assert { .. } | Stmt::ConcurrentAssert { .. } => Ok(Vec::new()),
        Stmt::Unknown { kind, .. } => Err(Error::unsupported(format!("statement `{kind}`"))),
    }
}

fn lower_assignment(left: &SvExpr, right: &SvExpr, module: &ir::Module) -> Result<Vec<ir::Action>> {
    let target = assignment_target(left)?;
    let width = module.signal_width(&target)?;
    let value = lower_expr(right, module)?.resize(width, module)?;
    Ok(vec![ir::Action::Assign { target, value }])
}

fn lower_condition(conditions: &[SvExpr], module: &ir::Module) -> Result<ir::Expr> {
    let mut lowered = conditions.iter().map(|expr| {
        let expr = lower_expr(expr, module)?;
        expr.boolize(module)
    });
    let Some(first) = lowered.next() else {
        return Ok(ir::Expr::Const { value: 1, width: 1 });
    };
    lowered.try_fold(first?, |acc, expr| {
        Ok(ir::Expr::Binary {
            op: ir::BinaryOp::LogicalAnd,
            left: Box::new(acc),
            right: Box::new(expr?),
            width: 1,
        })
    })
}

fn assignment_target(expr: &SvExpr) -> Result<String> {
    match expr {
        SvExpr::NamedValue { symbol, .. } => Ok(symbol.name.clone()),
        _ => Err(Error::unsupported("assignment target is not a named value")),
    }
}

fn lower_events(event: &EventControl) -> Result<Vec<ir::Event>> {
    match event {
        EventControl::List { events, .. } => {
            let mut lowered = Vec::new();
            for event in events {
                lowered.extend(lower_events(event)?);
            }
            Ok(lowered)
        }
        EventControl::Signal { edge, expr, .. } => Ok(vec![ir::Event {
            edge: match edge {
                SvEdge::Pos => ir::Edge::Pos,
                SvEdge::Neg => ir::Edge::Neg,
                SvEdge::Any => ir::Edge::Any,
                SvEdge::Unknown(other) => {
                    return Err(Error::unsupported(format!("event edge `{other}`")));
                }
            },
            signal: match expr {
                SvExpr::NamedValue { symbol, .. } => symbol.name.clone(),
                _ => return Err(Error::unsupported("event expression is not a named value")),
            },
        }]),
        EventControl::Unknown { kind, .. } => {
            Err(Error::unsupported(format!("event control `{kind}`")))
        }
    }
}

fn lower_expr(expr: &SvExpr, module: &ir::Module) -> Result<ir::Expr> {
    if let SvExpr::NamedValue { symbol, .. } = expr
        && module.signal(&symbol.name).is_some()
    {
        return Ok(ir::Expr::Signal(symbol.name.clone()));
    }

    if let Some(constant) = expr_constant(expr) {
        return const_expr(constant, expr_type_width(expr)?);
    }

    match expr {
        SvExpr::NamedValue { symbol, .. } => Err(Error::UnknownSignal(symbol.name.clone())),
        SvExpr::IntegerLiteral { value, .. } => const_expr(value, expr_type_width(expr)?),
        SvExpr::Unary {
            op, expr: operand, ..
        } => {
            let operand = lower_expr(operand, module)?;
            match op {
                SvUnaryOp::LogicalNot => Ok(ir::Expr::Unary {
                    op: ir::UnaryOp::LogicalNot,
                    expr: Box::new(operand.boolize(module)?),
                    width: 1,
                }),
                SvUnaryOp::BitwiseNot => {
                    let width = expr_type_width(expr)?.unwrap_or(operand.width(module)?);
                    Ok(ir::Expr::Unary {
                        op: ir::UnaryOp::BitwiseNot,
                        expr: Box::new(operand.resize(width, module)?),
                        width,
                    })
                }
                SvUnaryOp::Plus => Ok(operand),
                SvUnaryOp::Minus => {
                    let width = expr_type_width(expr)?.unwrap_or(operand.width(module)?);
                    Ok(ir::Expr::Unary {
                        op: ir::UnaryOp::Neg,
                        expr: Box::new(operand.resize(width, module)?),
                        width,
                    })
                }
                SvUnaryOp::Unknown(other) => {
                    Err(Error::unsupported(format!("unary operator `{other}`")))
                }
            }
        }
        SvExpr::Binary {
            op, left, right, ..
        } => lower_binary(op.clone(), left, right, expr_type_width(expr)?, module),
        SvExpr::Concatenation { operands, .. } => {
            let mut lowered = Vec::new();
            for operand in operands {
                lowered.push(lower_expr(operand, module)?);
            }
            Ok(ir::Expr::Concat(lowered))
        }
        SvExpr::Replication { count, concat, .. } => {
            let count = const_eval_usize(count, module)?;
            let value = lower_expr(concat, module)?;
            Ok(ir::Expr::Concat(vec![value; count]))
        }
        SvExpr::Conversion { expr: operand, .. } => {
            let operand = lower_expr(operand, module)?;
            if let Some(width) = expr_type_width(expr)? {
                operand.resize(width, module)
            } else {
                Ok(operand)
            }
        }
        SvExpr::Assignment { .. } => Err(Error::unsupported("assignment expression")),
        SvExpr::Unknown { kind, .. } => Err(Error::unsupported(format!("expression `{kind}`"))),
    }
}

fn lower_binary(
    op: SvBinaryOp,
    left: &SvExpr,
    right: &SvExpr,
    ty_width: Option<usize>,
    module: &ir::Module,
) -> Result<ir::Expr> {
    let left = lower_expr(left, module)?;
    let right = lower_expr(right, module)?;
    match op {
        SvBinaryOp::Add
        | SvBinaryOp::Subtract
        | SvBinaryOp::Multiply
        | SvBinaryOp::Divide
        | SvBinaryOp::Mod
        | SvBinaryOp::BitwiseAnd
        | SvBinaryOp::BitwiseOr
        | SvBinaryOp::BitwiseXor => {
            let width = ty_width.unwrap_or(left.width(module)?.max(right.width(module)?));
            Ok(ir::Expr::Binary {
                op: match op {
                    SvBinaryOp::Add => ir::BinaryOp::Add,
                    SvBinaryOp::Subtract => ir::BinaryOp::Sub,
                    SvBinaryOp::Multiply => ir::BinaryOp::Mul,
                    SvBinaryOp::Divide => ir::BinaryOp::UDiv,
                    SvBinaryOp::Mod => ir::BinaryOp::UMod,
                    SvBinaryOp::BitwiseAnd => ir::BinaryOp::BitAnd,
                    SvBinaryOp::BitwiseOr => ir::BinaryOp::BitOr,
                    SvBinaryOp::BitwiseXor => ir::BinaryOp::BitXor,
                    _ => unreachable!(),
                },
                left: Box::new(left.resize(width, module)?),
                right: Box::new(right.resize(width, module)?),
                width,
            })
        }
        SvBinaryOp::LogicalAnd | SvBinaryOp::LogicalOr => Ok(ir::Expr::Binary {
            op: match op {
                SvBinaryOp::LogicalAnd => ir::BinaryOp::LogicalAnd,
                SvBinaryOp::LogicalOr => ir::BinaryOp::LogicalOr,
                _ => unreachable!(),
            },
            left: Box::new(left.boolize(module)?),
            right: Box::new(right.boolize(module)?),
            width: 1,
        }),
        SvBinaryOp::Equality
        | SvBinaryOp::Inequality
        | SvBinaryOp::LessThan
        | SvBinaryOp::LessThanEqual
        | SvBinaryOp::GreaterThan
        | SvBinaryOp::GreaterThanEqual => {
            let width = left.width(module)?.max(right.width(module)?);
            Ok(ir::Expr::Binary {
                op: match op {
                    SvBinaryOp::Equality => ir::BinaryOp::Eq,
                    SvBinaryOp::Inequality => ir::BinaryOp::Neq,
                    SvBinaryOp::LessThan => ir::BinaryOp::Ult,
                    SvBinaryOp::LessThanEqual => ir::BinaryOp::Ule,
                    SvBinaryOp::GreaterThan => ir::BinaryOp::Ugt,
                    SvBinaryOp::GreaterThanEqual => ir::BinaryOp::Uge,
                    _ => unreachable!(),
                },
                left: Box::new(left.resize(width, module)?),
                right: Box::new(right.resize(width, module)?),
                width: 1,
            })
        }
        SvBinaryOp::ShiftLeft | SvBinaryOp::ShiftRight => {
            let width = ty_width.unwrap_or(left.width(module)?);
            Ok(ir::Expr::Binary {
                op: match op {
                    SvBinaryOp::ShiftLeft => ir::BinaryOp::Shl,
                    SvBinaryOp::ShiftRight => ir::BinaryOp::LShr,
                    _ => unreachable!(),
                },
                left: Box::new(left.resize(width, module)?),
                right: Box::new(right.resize(width, module)?),
                width,
            })
        }
        SvBinaryOp::Unknown(other) => Err(Error::unsupported(format!("binary operator `{other}`"))),
    }
}

fn expr_constant(expr: &SvExpr) -> Option<&str> {
    match expr {
        SvExpr::NamedValue { constant, .. }
        | SvExpr::IntegerLiteral { constant, .. }
        | SvExpr::Unary { constant, .. }
        | SvExpr::Binary { constant, .. }
        | SvExpr::Concatenation { constant, .. }
        | SvExpr::Replication { constant, .. }
        | SvExpr::Conversion { constant, .. } => constant.as_deref(),
        SvExpr::Assignment { .. } | SvExpr::Unknown { .. } => None,
    }
}

fn expr_type_width(expr: &SvExpr) -> Result<Option<usize>> {
    expr.ty().map(data_type_width).transpose()
}

fn const_eval_usize(expr: &SvExpr, module: &ir::Module) -> Result<usize> {
    if let Some(constant) = expr_constant(expr) {
        return parse_sv_literal(constant).and_then(|literal| {
            usize::try_from(literal.value).map_err(|_| Error::InvalidLiteral(constant.to_string()))
        });
    }
    match lower_expr(expr, module)? {
        ir::Expr::Const { value, .. } => {
            usize::try_from(value).map_err(|_| Error::InvalidLiteral(format!("{value}")))
        }
        _ => Err(Error::unsupported("non-constant replication count")),
    }
}

fn const_expr(raw: &str, width_hint: Option<usize>) -> Result<ir::Expr> {
    let literal = parse_sv_literal(raw)?;
    let width = width_hint.or(literal.width).unwrap_or_else(|| {
        literal
            .value
            .checked_ilog2()
            .map_or(1, |bits| bits as usize + 1)
    });
    let value = mask_value(literal.value, width);
    Ok(ir::Expr::Const { value, width })
}

#[derive(Clone, Copy, Debug)]
struct ParsedLiteral {
    width: Option<usize>,
    value: u128,
}

fn parse_sv_literal(raw: &str) -> Result<ParsedLiteral> {
    let literal: String = raw.chars().filter(|ch| *ch != '_').collect();
    let literal = literal.trim();
    if literal.is_empty() {
        return Err(Error::InvalidLiteral(raw.to_string()));
    }

    if let Some((size, rest)) = literal.split_once('\'') {
        let width = if size.trim().is_empty() {
            None
        } else {
            Some(
                size.trim()
                    .parse()
                    .map_err(|_| Error::InvalidLiteral(raw.to_string()))?,
            )
        };
        let rest = rest.trim_start_matches(['s', 'S']);
        let Some((base, digits)) = rest.split_at_checked(1) else {
            return Err(Error::InvalidLiteral(raw.to_string()));
        };
        let radix = match base {
            "b" | "B" => 2,
            "o" | "O" => 8,
            "d" | "D" => 10,
            "h" | "H" => 16,
            _ => return Err(Error::InvalidLiteral(raw.to_string())),
        };
        if digits.contains(['x', 'X', 'z', 'Z', '?']) {
            return Err(Error::unsupported(format!("four-state literal `{raw}`")));
        }
        let value =
            u128::from_str_radix(digits, radix).map_err(|_| Error::InvalidLiteral(raw.into()))?;
        return Ok(ParsedLiteral { width, value });
    }

    let value = literal
        .parse()
        .map_err(|_| Error::InvalidLiteral(raw.to_string()))?;
    Ok(ParsedLiteral { width: None, value })
}

fn mask_value(value: u128, width: usize) -> u128 {
    if width >= u128::BITS as usize {
        value
    } else {
        value & ((1u128 << width) - 1)
    }
}

fn data_type_width(ty: &DataType) -> Result<usize> {
    match ty {
        DataType::Scalar(_) => Ok(1),
        DataType::PredefinedInteger(integer) => Ok(match integer.kind {
            PredefinedIntegerKind::Byte => 8,
            PredefinedIntegerKind::ShortInt => 16,
            PredefinedIntegerKind::Int | PredefinedIntegerKind::Integer => 32,
            PredefinedIntegerKind::LongInt | PredefinedIntegerKind::Time => 64,
            PredefinedIntegerKind::Unknown(_) => {
                return Err(Error::unsupported("unknown predefined integer type"));
            }
        }),
        DataType::PackedArray { element, range } => {
            Ok(data_type_width(element)? * range_width(range)?)
        }
        DataType::Enum { base, .. } => data_type_width(base),
        DataType::PackedStruct { fields, .. } => fields
            .iter()
            .try_fold(0usize, |acc, field| Ok(acc + data_type_width(&field.ty)?)),
        DataType::PackedUnion { fields, .. } => fields
            .iter()
            .map(|field| data_type_width(&field.ty))
            .try_fold(0usize, |acc, width| Ok(acc.max(width?))),
        DataType::Alias { name, .. } => Err(Error::unsupported(format!("type alias `{name}`"))),
        DataType::Unknown { kind, name } => Err(Error::unsupported(format!(
            "type `{kind}`{}",
            name.as_ref()
                .map(|name| format!(" named `{name}`"))
                .unwrap_or_default()
        ))),
        DataType::Floating(floating) => Err(Error::unsupported(format!(
            "floating type `{}`",
            floating_kind_name(&floating.kind)
        ))),
        other => Err(Error::unsupported(format!("non-packed type `{other:?}`"))),
    }
}

fn range_width(range: &TypeRange) -> Result<usize> {
    match range {
        TypeRange::Range { left, right } => Ok((*left - *right).unsigned_abs() as usize + 1),
        TypeRange::Unknown(raw) => Err(Error::width(format!("unknown range `{raw}`"))),
    }
}

fn floating_kind_name(kind: &FloatingKind) -> &str {
    match kind {
        FloatingKind::Real => "real",
        FloatingKind::ShortReal => "shortreal",
        FloatingKind::RealTime => "realtime",
        FloatingKind::Unknown(other) => other,
    }
}

#[allow(dead_code)]
fn scalar_kind_name(kind: &ScalarKind) -> &str {
    match kind {
        ScalarKind::Bit => "bit",
        ScalarKind::Logic => "logic",
        ScalarKind::Reg => "reg",
        ScalarKind::Unknown(other) => other,
    }
}
