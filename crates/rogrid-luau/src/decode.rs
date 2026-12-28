use std::fmt;

use crate::ast::{
    AstFunctionType, AstTableIndexer, AstTableProp, AstType, AstTypeOrPack, AstTypePack, Block,
    Expr, FunctionExpr, GenericParam, LocalBinding, LocalId, Stat, TableItem, TableItemKind,
    UnaryOp,
};
use crate::{HotComment, Position, Span, SyntaxError, constants};

pub struct DecodedParseResult {
    pub lines: usize,
    pub hot_comments: Vec<HotComment>,
    pub errors: Vec<SyntaxError>,
    pub root: Block,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    UnexpectedEof,
    InvalidMagic(u32),
    UnsupportedVersion(u8),
    InvalidTag(&'static str, u8),
    MaxDepthExceeded,
    TrailingBytes(usize),
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnexpectedEof => write!(f, "unexpected end of binary AST stream"),
            Self::InvalidMagic(m) => write!(f, "invalid binary AST magic: 0x{m:08x}"),
            Self::UnsupportedVersion(v) => write!(f, "unsupported binary AST version: {v}"),
            Self::InvalidTag(kind, tag) => write!(f, "invalid {kind} tag: {tag}"),
            Self::MaxDepthExceeded => write!(
                f,
                "AST nesting depth exceeded maximum limit ({})",
                constants::MAX_AST_DECODE_DEPTH
            ),
            Self::TrailingBytes(n) => write!(f, "binary AST stream had {n} trailing bytes"),
        }
    }
}

pub fn decode_parse_result(data: &[u8]) -> Result<DecodedParseResult, DecodeError> {
    let mut reader = BinReader {
        data,
        pos: 0,
        depth: 0,
    };

    let magic = reader.read_u32()?;
    if magic != constants::AST_BIN_MAGIC {
        return Err(DecodeError::InvalidMagic(magic));
    }
    let version = reader.read_u8()?;
    if version != constants::AST_BIN_VERSION {
        return Err(DecodeError::UnsupportedVersion(version));
    }

    let lines = reader.read_u64()? as usize;

    let hc_len = reader.read_u32()? as usize;
    let mut hot_comments = Vec::with_capacity(hc_len);
    for _ in 0..hc_len {
        let header = reader.read_bool()?;
        let content = reader.read_string()?;
        let span = reader.read_span()?;
        hot_comments.push(HotComment {
            header,
            content,
            span,
        });
    }

    let err_len = reader.read_u32()? as usize;
    let mut errors = Vec::with_capacity(err_len);
    for _ in 0..err_len {
        let message = reader.read_string()?;
        let span = reader.read_span()?;
        errors.push(SyntaxError { message, span });
    }

    let root = reader.read_block()?;

    if reader.pos != reader.data.len() {
        return Err(DecodeError::TrailingBytes(reader.data.len() - reader.pos));
    }

    Ok(DecodedParseResult {
        lines,
        hot_comments,
        errors,
        root,
    })
}

struct BinReader<'a> {
    data: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> BinReader<'a> {
    fn enter(&mut self) -> Result<(), DecodeError> {
        self.depth += 1;
        if self.depth > constants::MAX_AST_DECODE_DEPTH {
            return Err(DecodeError::MaxDepthExceeded);
        }
        Ok(())
    }

    fn leave(&mut self) {
        self.depth -= 1;
    }

    fn read_slice(&mut self, len: usize) -> Result<&'a [u8], DecodeError> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or(DecodeError::UnexpectedEof)?;
        if end > self.data.len() {
            return Err(DecodeError::UnexpectedEof);
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_u8(&mut self) -> Result<u8, DecodeError> {
        Ok(self.read_slice(1)?[0])
    }

    fn read_bool(&mut self) -> Result<bool, DecodeError> {
        Ok(self.read_u8()? != 0)
    }

    fn read_u32(&mut self) -> Result<u32, DecodeError> {
        let bytes: [u8; 4] = self.read_slice(4)?.try_into().unwrap();
        Ok(u32::from_le_bytes(bytes))
    }

    fn read_u64(&mut self) -> Result<u64, DecodeError> {
        let bytes: [u8; 8] = self.read_slice(8)?.try_into().unwrap();
        Ok(u64::from_le_bytes(bytes))
    }

    fn read_f64(&mut self) -> Result<f64, DecodeError> {
        let bytes: [u8; 8] = self.read_slice(8)?.try_into().unwrap();
        Ok(f64::from_le_bytes(bytes))
    }

    fn read_bytes(&mut self) -> Result<Vec<u8>, DecodeError> {
        let len = self.read_u32()? as usize;
        Ok(self.read_slice(len)?.to_vec())
    }

    fn read_string(&mut self) -> Result<String, DecodeError> {
        let len = self.read_u32()? as usize;
        let bytes = self.read_slice(len)?;
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }

    fn read_span(&mut self) -> Result<Span, DecodeError> {
        let begin = Position {
            line: self.read_u32()?,
            column: self.read_u32()?,
        };
        let end = Position {
            line: self.read_u32()?,
            column: self.read_u32()?,
        };
        Ok(Span { begin, end })
    }

    fn read_local_binding(&mut self) -> Result<LocalBinding, DecodeError> {
        let id = LocalId(self.read_u32()?);
        let name = self.read_string()?;
        let is_const = self.read_bool()?;
        let is_exported = self.read_bool()?;
        let annotation = if self.read_bool()? {
            Some(self.read_type()?)
        } else {
            None
        };
        let span = self.read_span()?;
        Ok(LocalBinding {
            id,
            name,
            is_const,
            is_exported,
            annotation,
            span,
        })
    }

    fn read_local_vec(&mut self) -> Result<Vec<LocalBinding>, DecodeError> {
        let len = self.read_u32()? as usize;
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            out.push(self.read_local_binding()?);
        }
        Ok(out)
    }

    fn read_expr_vec(&mut self) -> Result<Vec<Expr>, DecodeError> {
        let len = self.read_u32()? as usize;
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            out.push(self.read_expr()?);
        }
        Ok(out)
    }

    fn read_type_vec(&mut self) -> Result<Vec<AstType>, DecodeError> {
        let len = self.read_u32()? as usize;
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            out.push(self.read_type()?);
        }
        Ok(out)
    }

    fn read_block(&mut self) -> Result<Block, DecodeError> {
        self.enter()?;
        let len = self.read_u32()? as usize;
        let mut body = Vec::with_capacity(len);
        for _ in 0..len {
            body.push(self.read_stat()?);
        }
        let span = self.read_span()?;
        self.leave();
        Ok(Block { body, span })
    }

    fn read_function_expr(&mut self) -> Result<FunctionExpr, DecodeError> {
        self.enter()?;
        let params = self.read_local_vec()?;
        let return_types = self.read_type_vec()?;
        let is_vararg = self.read_bool()?;
        let body = self.read_block()?;
        let span = self.read_span()?;
        self.leave();
        Ok(FunctionExpr {
            params,
            return_types,
            is_vararg,
            body,
            span,
        })
    }

    // Separate per-variant helpers keep each stack frame tiny in unoptimized debug builds
    // so deeply nested Luau files (hundreds of `elseif`s, concats, or UI calls) never overflow.
    fn read_stat(&mut self) -> Result<Stat, DecodeError> {
        self.enter()?;
        let tag = self.read_u8()?;
        let res = match tag {
            0 => self.read_stat_local(),
            1 => self.read_stat_local_fn(),
            2 => self.read_stat_fn(),
            3 => self.read_stat_assign(),
            4 => self.read_stat_compound_assign(),
            5 => self.read_stat_return(),
            6 => self.read_stat_expr(),
            7 => self.read_stat_type_alias(),
            8 => self.read_stat_type_fn(),
            9 => self.read_stat_if(),
            10 => self.read_stat_while(),
            11 => self.read_stat_repeat(),
            12 => self.read_stat_for(),
            13 => self.read_stat_for_in(),
            14 => self.read_stat_block(),
            15 => self.read_stat_try_catch(),
            16 => Ok(Stat::Other {
                span: self.read_span()?,
            }),
            other => Err(DecodeError::InvalidTag("Stat", other)),
        };
        self.leave();
        res
    }

    #[inline(never)]
    fn read_stat_local(&mut self) -> Result<Stat, DecodeError> {
        let vars = self.read_local_vec()?;
        let values = self.read_expr_vec()?;
        let is_const = self.read_bool()?;
        let is_exported = self.read_bool()?;
        let span = self.read_span()?;
        Ok(Stat::Local {
            vars,
            values,
            is_const,
            is_exported,
            span,
        })
    }

    #[inline(never)]
    fn read_stat_local_fn(&mut self) -> Result<Stat, DecodeError> {
        let name = self.read_local_binding()?;
        let func = Box::new(self.read_function_expr()?);
        let is_const = self.read_bool()?;
        let span = self.read_span()?;
        Ok(Stat::LocalFunction {
            name,
            func,
            is_const,
            span,
        })
    }

    #[inline(never)]
    fn read_stat_fn(&mut self) -> Result<Stat, DecodeError> {
        let name = Box::new(self.read_expr()?);
        let func = Box::new(self.read_function_expr()?);
        let span = self.read_span()?;
        Ok(Stat::Function { name, func, span })
    }

    #[inline(never)]
    fn read_stat_assign(&mut self) -> Result<Stat, DecodeError> {
        let vars = self.read_expr_vec()?;
        let values = self.read_expr_vec()?;
        let span = self.read_span()?;
        Ok(Stat::Assign { vars, values, span })
    }

    #[inline(never)]
    fn read_stat_compound_assign(&mut self) -> Result<Stat, DecodeError> {
        let var = Box::new(self.read_expr()?);
        let value = Box::new(self.read_expr()?);
        let span = self.read_span()?;
        Ok(Stat::CompoundAssign { var, value, span })
    }

    #[inline(never)]
    fn read_stat_return(&mut self) -> Result<Stat, DecodeError> {
        let values = self.read_expr_vec()?;
        let span = self.read_span()?;
        Ok(Stat::Return { values, span })
    }

    #[inline(never)]
    fn read_stat_expr(&mut self) -> Result<Stat, DecodeError> {
        let expr = Box::new(self.read_expr()?);
        let span = self.read_span()?;
        Ok(Stat::Expr { expr, span })
    }

    #[inline(never)]
    fn read_stat_type_alias(&mut self) -> Result<Stat, DecodeError> {
        let name = self.read_string()?;
        let exported = self.read_bool()?;
        let generics = self.read_generics(Self::read_type)?;
        let generic_packs = self.read_generics(Self::read_pack)?;
        let ty = self.read_type()?;
        let span = self.read_span()?;
        Ok(Stat::TypeAlias {
            name,
            exported,
            generics,
            generic_packs,
            ty,
            span,
        })
    }

    #[inline(never)]
    fn read_stat_type_fn(&mut self) -> Result<Stat, DecodeError> {
        let name = self.read_string()?;
        let exported = self.read_bool()?;
        let body = if self.read_bool()? {
            Some(Box::new(self.read_function_expr()?))
        } else {
            None
        };
        let span = self.read_span()?;
        Ok(Stat::TypeFunction {
            name,
            exported,
            body,
            span,
        })
    }

    #[inline(never)]
    fn read_stat_if(&mut self) -> Result<Stat, DecodeError> {
        let condition = Box::new(self.read_expr()?);
        let condition_local = if self.read_bool()? {
            Some(Box::new(self.read_local_binding()?))
        } else {
            None
        };
        let then_body = self.read_block()?;
        let else_body = if self.read_bool()? {
            Some(Box::new(self.read_stat()?))
        } else {
            None
        };
        let span = self.read_span()?;
        Ok(Stat::If {
            condition,
            condition_local,
            then_body,
            else_body,
            span,
        })
    }

    #[inline(never)]
    fn read_stat_while(&mut self) -> Result<Stat, DecodeError> {
        let condition = Box::new(self.read_expr()?);
        let condition_local = if self.read_bool()? {
            Some(Box::new(self.read_local_binding()?))
        } else {
            None
        };
        let body = self.read_block()?;
        let span = self.read_span()?;
        Ok(Stat::While {
            condition,
            condition_local,
            body,
            span,
        })
    }

    #[inline(never)]
    fn read_stat_repeat(&mut self) -> Result<Stat, DecodeError> {
        let body = self.read_block()?;
        let condition = Box::new(self.read_expr()?);
        let span = self.read_span()?;
        Ok(Stat::Repeat {
            body,
            condition,
            span,
        })
    }

    #[inline(never)]
    fn read_stat_for(&mut self) -> Result<Stat, DecodeError> {
        let var = Box::new(self.read_local_binding()?);
        let from = Box::new(self.read_expr()?);
        let to = Box::new(self.read_expr()?);
        let step = if self.read_bool()? {
            Some(Box::new(self.read_expr()?))
        } else {
            None
        };
        let body = self.read_block()?;
        let span = self.read_span()?;
        Ok(Stat::For {
            var,
            from,
            to,
            step,
            body,
            span,
        })
    }

    #[inline(never)]
    fn read_stat_for_in(&mut self) -> Result<Stat, DecodeError> {
        let vars = self.read_local_vec()?;
        let values = self.read_expr_vec()?;
        let body = self.read_block()?;
        let span = self.read_span()?;
        Ok(Stat::ForIn {
            vars,
            values,
            body,
            span,
        })
    }

    #[inline(never)]
    fn read_stat_block(&mut self) -> Result<Stat, DecodeError> {
        Ok(Stat::Block {
            block: self.read_block()?,
        })
    }

    #[inline(never)]
    fn read_stat_try_catch(&mut self) -> Result<Stat, DecodeError> {
        let try_body = self.read_block()?;
        let catch_var = if self.read_bool()? {
            Some(self.read_local_binding()?)
        } else {
            None
        };
        let catch_body = self.read_block()?;
        let span = self.read_span()?;
        Ok(Stat::TryCatch {
            try_body,
            catch_var,
            catch_body,
            span,
        })
    }

    fn read_expr(&mut self) -> Result<Expr, DecodeError> {
        self.enter()?;
        let tag = self.read_u8()?;
        let res = match tag {
            0 => Ok(Expr::Nil {
                span: self.read_span()?,
            }),
            1 => Ok(Expr::Bool {
                value: self.read_bool()?,
                span: self.read_span()?,
            }),
            2 => self.read_expr_number(),
            3 => self.read_expr_string(),
            4 => self.read_expr_local(),
            5 => self.read_expr_global(),
            6 => self.read_expr_group(),
            7 => self.read_expr_unary(),
            8 => self.read_expr_binary(),
            9 => self.read_expr_index_name(),
            10 => self.read_expr_index_expr(),
            11 => self.read_expr_call(),
            12 => self.read_expr_function(),
            13 => self.read_expr_table(),
            14 => self.read_expr_type_assertion(),
            15 => self.read_expr_if_else(),
            16 => self.read_expr_interp_string(),
            17 => self.read_expr_instantiate(),
            18 => Ok(Expr::Other {
                span: self.read_span()?,
            }),
            19 => Ok(Expr::Varargs {
                span: self.read_span()?,
            }),
            other => Err(DecodeError::InvalidTag("Expr", other)),
        };
        self.leave();
        res
    }

    #[inline(never)]
    fn read_expr_number(&mut self) -> Result<Expr, DecodeError> {
        let raw = self.read_f64()?;
        Ok(Expr::Number {
            value: raw.is_finite().then_some(raw),
            span: self.read_span()?,
        })
    }

    #[inline(never)]
    fn read_expr_string(&mut self) -> Result<Expr, DecodeError> {
        let raw_bytes = self.read_bytes()?;
        let value = String::from_utf8_lossy(&raw_bytes).into_owned();
        let span = self.read_span()?;
        Ok(Expr::String {
            value,
            raw_bytes,
            span,
        })
    }

    #[inline(never)]
    fn read_expr_local(&mut self) -> Result<Expr, DecodeError> {
        Ok(Expr::Local {
            id: LocalId(self.read_u32()?),
            name: self.read_string()?,
            span: self.read_span()?,
        })
    }

    #[inline(never)]
    fn read_expr_global(&mut self) -> Result<Expr, DecodeError> {
        Ok(Expr::Global {
            name: self.read_string()?,
            span: self.read_span()?,
        })
    }

    #[inline(never)]
    fn read_expr_group(&mut self) -> Result<Expr, DecodeError> {
        Ok(Expr::Group {
            expr: Box::new(self.read_expr()?),
            span: self.read_span()?,
        })
    }

    #[inline(never)]
    fn read_expr_unary(&mut self) -> Result<Expr, DecodeError> {
        let op = match self.read_u8()? {
            0 => UnaryOp::Not,
            1 => UnaryOp::Minus,
            2 => UnaryOp::Len,
            other => return Err(DecodeError::InvalidTag("UnaryOp", other)),
        };
        let expr = Box::new(self.read_expr()?);
        let span = self.read_span()?;
        Ok(Expr::Unary { op, expr, span })
    }

    #[inline(never)]
    fn read_expr_binary(&mut self) -> Result<Expr, DecodeError> {
        let left = Box::new(self.read_expr()?);
        let right = Box::new(self.read_expr()?);
        let span = self.read_span()?;
        Ok(Expr::Binary { left, right, span })
    }

    #[inline(never)]
    fn read_expr_index_name(&mut self) -> Result<Expr, DecodeError> {
        let expr = Box::new(self.read_expr()?);
        let index = self.read_string()?;
        let span = self.read_span()?;
        Ok(Expr::IndexName { expr, index, span })
    }

    #[inline(never)]
    fn read_expr_index_expr(&mut self) -> Result<Expr, DecodeError> {
        let expr = Box::new(self.read_expr()?);
        let index = Box::new(self.read_expr()?);
        let span = self.read_span()?;
        Ok(Expr::IndexExpr { expr, index, span })
    }

    #[inline(never)]
    fn read_expr_call(&mut self) -> Result<Expr, DecodeError> {
        let func = Box::new(self.read_expr()?);
        let args = self.read_expr_vec()?;
        let is_self = self.read_bool()?;
        let span = self.read_span()?;
        Ok(Expr::Call {
            func,
            args,
            is_self,
            span,
        })
    }

    #[inline(never)]
    fn read_expr_function(&mut self) -> Result<Expr, DecodeError> {
        Ok(Expr::Function {
            func: Box::new(self.read_function_expr()?),
        })
    }

    #[inline(never)]
    fn read_expr_table(&mut self) -> Result<Expr, DecodeError> {
        let items_len = self.read_u32()? as usize;
        let mut items = Vec::with_capacity(items_len);
        for _ in 0..items_len {
            let kind = match self.read_u8()? {
                0 => TableItemKind::List,
                1 => TableItemKind::Record,
                2 => TableItemKind::General,
                other => return Err(DecodeError::InvalidTag("TableItemKind", other)),
            };
            let key = if self.read_bool()? {
                Some(self.read_expr()?)
            } else {
                None
            };
            let value = self.read_expr()?;
            let span = self.read_span()?;
            items.push(TableItem {
                kind,
                key,
                value,
                span,
            });
        }
        let span = self.read_span()?;
        Ok(Expr::Table { items, span })
    }

    #[inline(never)]
    fn read_expr_type_assertion(&mut self) -> Result<Expr, DecodeError> {
        let expr = Box::new(self.read_expr()?);
        let ty = Box::new(self.read_type()?);
        let span = self.read_span()?;
        Ok(Expr::TypeAssertion { expr, ty, span })
    }

    #[inline(never)]
    fn read_expr_if_else(&mut self) -> Result<Expr, DecodeError> {
        let condition = Box::new(self.read_expr()?);
        let condition_local = if self.read_bool()? {
            Some(Box::new(self.read_local_binding()?))
        } else {
            None
        };
        let then_expr = Box::new(self.read_expr()?);
        let else_expr = if self.read_bool()? {
            Some(Box::new(self.read_expr()?))
        } else {
            None
        };
        let span = self.read_span()?;
        Ok(Expr::IfElse {
            condition,
            condition_local,
            then_expr,
            else_expr,
            span,
        })
    }

    #[inline(never)]
    fn read_expr_interp_string(&mut self) -> Result<Expr, DecodeError> {
        let expressions = self.read_expr_vec()?;
        let span = self.read_span()?;
        Ok(Expr::InterpString { expressions, span })
    }

    #[inline(never)]
    fn read_expr_instantiate(&mut self) -> Result<Expr, DecodeError> {
        let expr = Box::new(self.read_expr()?);
        let type_args = self.read_type_vec()?;
        let span = self.read_span()?;
        Ok(Expr::Instantiate {
            expr,
            type_args,
            span,
        })
    }

    fn read_generics<T>(
        &mut self,
        read: fn(&mut Self) -> Result<T, DecodeError>,
    ) -> Result<Vec<GenericParam<T>>, DecodeError> {
        let n = self.read_u32()?;
        let mut params = Vec::with_capacity(n as usize);
        for _ in 0..n {
            let name = self.read_string()?;
            let span = self.read_span()?;
            let (default_span, default) = if self.read_bool()? {
                (Some(self.read_span()?), Some(read(self)?))
            } else {
                (None, None)
            };
            params.push(GenericParam {
                name,
                span,
                default_span,
                default,
            });
        }
        Ok(params)
    }

    fn read_tail(&mut self) -> Result<Option<Box<AstTypePack>>, DecodeError> {
        self.read_bool()?
            .then(|| self.read_pack().map(Box::new))
            .transpose()
    }

    fn read_pack(&mut self) -> Result<AstTypePack, DecodeError> {
        self.enter()?;
        let pack = match self.read_u8()? {
            0 => AstTypePack::Explicit {
                types: self.read_type_vec()?,
                tail: self.read_tail()?,
                span: self.read_span()?,
            },
            1 => AstTypePack::Variadic {
                ty: Box::new(self.read_type()?),
                span: self.read_span()?,
            },
            2 => AstTypePack::Generic {
                name: self.read_string()?,
                span: self.read_span()?,
            },
            3 => AstTypePack::Unsupported {
                span: self.read_span()?,
            },
            tag => return Err(DecodeError::InvalidTag("AstTypePack", tag)),
        };
        self.leave();
        Ok(pack)
    }

    #[inline(never)]
    fn read_function_type(&mut self) -> Result<AstType, DecodeError> {
        let signature = Box::new(AstFunctionType {
            generics: self.read_generics(Self::read_type)?,
            generic_packs: self.read_generics(Self::read_pack)?,
            params: self.read_type_vec()?,
            tail: self.read_tail()?,
            return_pack: self.read_pack()?,
        });
        Ok(AstType::Function {
            signature,
            span: self.read_span()?,
        })
    }

    fn read_type(&mut self) -> Result<AstType, DecodeError> {
        self.enter()?;
        let tag = self.read_u8()?;
        let res = match tag {
            0 => Ok(AstType::Nil {
                span: self.read_span()?,
            }),
            1 => self.read_type_ref(),
            2 => Ok(AstType::LiteralBool {
                value: self.read_bool()?,
                span: self.read_span()?,
            }),
            3 => Ok(AstType::LiteralString {
                value: self.read_string()?,
                span: self.read_span()?,
            }),
            4 => Ok(AstType::Union {
                types: self.read_type_vec()?,
                span: self.read_span()?,
            }),
            5 => Ok(AstType::Intersection {
                types: self.read_type_vec()?,
                span: self.read_span()?,
            }),
            6 => self.read_type_table(),
            7 => Ok(AstType::Unsupported {
                span: self.read_span()?,
            }),
            8 => Ok(AstType::Unknown),
            9 => Ok(AstType::Typeof {
                expr: Box::new(self.read_expr()?),
                span: self.read_span()?,
            }),
            10 => self.read_function_type(),
            other => Err(DecodeError::InvalidTag("AstType", other)),
        };
        self.leave();
        res
    }

    #[inline(never)]
    fn read_type_ref(&mut self) -> Result<AstType, DecodeError> {
        let prefix = if self.read_bool()? {
            Some(self.read_string()?)
        } else {
            None
        };
        let prefix_local = self
            .read_bool()?
            .then(|| self.read_u32().map(LocalId))
            .transpose()?;
        let name = self.read_string()?;
        let n = self.read_u32()?;
        let mut params = Vec::with_capacity(n as usize);
        for _ in 0..n {
            params.push(if self.read_bool()? {
                AstTypeOrPack::Pack(self.read_pack()?)
            } else {
                AstTypeOrPack::Type(self.read_type()?)
            });
        }
        let span = self.read_span()?;
        Ok(AstType::Reference {
            prefix,
            prefix_local,
            name,
            params,
            span,
        })
    }

    #[inline(never)]
    fn read_type_table(&mut self) -> Result<AstType, DecodeError> {
        let props_len = self.read_u32()? as usize;
        let mut props = Vec::with_capacity(props_len);
        for _ in 0..props_len {
            let name = self.read_string()?;
            let ty = self.read_type()?;
            let span = self.read_span()?;
            props.push(AstTableProp { name, ty, span });
        }
        let indexer = if self.read_bool()? {
            let key = self.read_type()?;
            let value = self.read_type()?;
            let span = self.read_span()?;
            Some(Box::new(AstTableIndexer { key, value, span }))
        } else {
            None
        };
        let span = self.read_span()?;
        Ok(AstType::Table {
            props,
            indexer,
            span,
        })
    }
}
