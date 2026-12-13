use crate::b64;
use crate::error::{AuthError, FieldProblem, Part};
use crate::json::{Object, Value};

#[derive(Clone, Copy)]
pub(crate) struct Fields<'a> {
    object: &'a Object,
    part: Part,
}

impl<'a> Fields<'a> {
    pub(crate) fn new(object: &'a Object, part: Part) -> Self {
        Self { object, part }
    }

    pub(crate) fn error(&self, field: &'static str, problem: FieldProblem) -> AuthError {
        AuthError::field(self.part, field, problem)
    }

    pub(crate) fn get(&self, field: &'static str) -> Option<&'a Value> {
        self.object.get(field)
    }

    pub(crate) fn require(&self, field: &'static str) -> Result<&'a Value, AuthError> {
        self.get(field)
            .ok_or_else(|| self.error(field, FieldProblem::Missing))
    }

    pub(crate) fn text_opt(
        &self,
        field: &'static str,
        max_len: usize,
    ) -> Result<Option<&'a str>, AuthError> {
        match self.get(field) {
            None => Ok(None),
            Some(Value::String(s)) if s.len() > max_len => {
                Err(self.error(field, FieldProblem::TooLong))
            }
            Some(Value::String(s)) if s.chars().any(char::is_control) => {
                Err(self.error(field, FieldProblem::Invalid))
            }
            Some(Value::String(s)) => Ok(Some(s)),
            Some(_) => Err(self.error(field, FieldProblem::WrongType)),
        }
    }

    pub(crate) fn text(&self, field: &'static str, max_len: usize) -> Result<&'a str, AuthError> {
        self.text_opt(field, max_len)?
            .ok_or_else(|| self.error(field, FieldProblem::Missing))
    }

    pub(crate) fn text_or_empty(
        &self,
        field: &'static str,
        max_len: usize,
    ) -> Result<String, AuthError> {
        Ok(self
            .text_opt(field, max_len)?
            .unwrap_or_default()
            .to_owned())
    }

    pub(crate) fn opaque_text_or_empty(
        &self,
        field: &'static str,
        max_len: usize,
    ) -> Result<String, AuthError> {
        match self.get(field) {
            None => Ok(String::new()),
            Some(Value::String(s)) if s.len() > max_len => {
                Err(self.error(field, FieldProblem::TooLong))
            }
            Some(Value::String(s)) => Ok(s.clone()),
            Some(_) => Err(self.error(field, FieldProblem::WrongType)),
        }
    }

    pub(crate) fn checked_text(
        &self,
        field: &'static str,
        max_len: usize,
        valid: impl Fn(&str) -> bool,
    ) -> Result<String, AuthError> {
        let s = self.text_opt(field, max_len)?.unwrap_or_default();
        if s.is_empty() || valid(s) {
            Ok(s.to_owned())
        } else {
            Err(self.error(field, FieldProblem::Invalid))
        }
    }

    pub(crate) fn int_opt(&self, field: &'static str) -> Result<Option<i64>, AuthError> {
        match self.get(field) {
            None => Ok(None),
            Some(Value::Int(i)) => Ok(Some(*i)),
            Some(_) => Err(self.error(field, FieldProblem::WrongType)),
        }
    }

    pub(crate) fn int(&self, field: &'static str) -> Result<i64, AuthError> {
        self.int_opt(field)?
            .ok_or_else(|| self.error(field, FieldProblem::Missing))
    }

    pub(crate) fn i32_or_zero(&self, field: &'static str) -> Result<i32, AuthError> {
        let v = self.int_opt(field)?.unwrap_or(0);
        i32::try_from(v).map_err(|_| self.error(field, FieldProblem::OutOfRange))
    }

    pub(crate) fn ranged<T: TryFrom<i64>>(
        &self,
        field: &'static str,
        range: std::ops::RangeInclusive<i64>,
        default: Option<i64>,
    ) -> Result<T, AuthError> {
        let v = match (self.int_opt(field)?, default) {
            (Some(v), _) | (None, Some(v)) => v,
            (None, None) => return Err(self.error(field, FieldProblem::Missing)),
        };
        if !range.contains(&v) {
            return Err(self.error(field, FieldProblem::OutOfRange));
        }
        T::try_from(v).map_err(|_| self.error(field, FieldProblem::OutOfRange))
    }

    pub(crate) fn number_opt(&self, field: &'static str) -> Result<Option<f64>, AuthError> {
        match self.get(field) {
            None => Ok(None),
            Some(Value::Float(f)) => Ok(Some(*f)),
            Some(Value::Int(i)) => Ok(Some(*i as f64)),
            Some(_) => Err(self.error(field, FieldProblem::WrongType)),
        }
    }

    pub(crate) fn bool_or_false(&self, field: &'static str) -> Result<bool, AuthError> {
        match self.get(field) {
            None => Ok(false),
            Some(Value::Bool(b)) => Ok(*b),
            Some(_) => Err(self.error(field, FieldProblem::WrongType)),
        }
    }

    pub(crate) fn array_or_empty(
        &self,
        field: &'static str,
        max_len: usize,
    ) -> Result<&'a [Value], AuthError> {
        match self.get(field) {
            None => Ok(&[]),
            Some(Value::Array(items)) if items.len() > max_len => {
                Err(self.error(field, FieldProblem::TooMany))
            }
            Some(Value::Array(items)) => Ok(items),
            Some(_) => Err(self.error(field, FieldProblem::WrongType)),
        }
    }

    pub(crate) fn object_at(
        &self,
        field: &'static str,
        value: &'a Value,
    ) -> Result<Fields<'a>, AuthError> {
        match value {
            Value::Object(o) => Ok(Fields::new(o, self.part)),
            _ => Err(self.error(field, FieldProblem::WrongType)),
        }
    }

    pub(crate) fn base64(
        &self,
        field: &'static str,
        max_decoded: usize,
    ) -> Result<Vec<u8>, AuthError> {
        let s = match self.get(field) {
            None => return Ok(Vec::new()),
            Some(Value::String(s)) => s,
            Some(_) => return Err(self.error(field, FieldProblem::WrongType)),
        };
        b64::standard(s, max_decoded).map_err(|e| match e {
            b64::Error::TooLong => self.error(field, FieldProblem::TooLong),
            b64::Error::Invalid => self.error(field, FieldProblem::Invalid),
        })
    }
}
