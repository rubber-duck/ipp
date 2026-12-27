//! Declaration validation within the input, node and depth bounds, and preparation of a
//! shareable plan, synchronously or as a cooperative asynchronous task.

use super::*;
use std::collections::HashSet;

fn supported(kind: DynamicPropertyKind) -> bool {
    matches!(
        kind,
        DynamicPropertyKind::F32
            | DynamicPropertyKind::I32
            | DynamicPropertyKind::U32
            | DynamicPropertyKind::Bool
            | DynamicPropertyKind::Vec2
            | DynamicPropertyKind::Vec3
            | DynamicPropertyKind::Vec4
            | DynamicPropertyKind::Mat2
            | DynamicPropertyKind::Mat3
            | DynamicPropertyKind::Mat4
            | DynamicPropertyKind::Text
    )
}

fn numeric(kind: DynamicPropertyKind) -> bool {
    matches!(
        kind,
        DynamicPropertyKind::F32
            | DynamicPropertyKind::I32
            | DynamicPropertyKind::U32
            | DynamicPropertyKind::Vec2
            | DynamicPropertyKind::Vec3
            | DynamicPropertyKind::Vec4
    )
}

fn signed_numeric(kind: DynamicPropertyKind) -> bool {
    numeric(kind) && kind != DynamicPropertyKind::U32
}

fn scalar_numeric(kind: DynamicPropertyKind) -> bool {
    matches!(
        kind,
        DynamicPropertyKind::F32 | DynamicPropertyKind::I32 | DynamicPropertyKind::U32
    )
}

fn check_type(
    declaration: &ExpressionDeclaration,
    index: usize,
    kinds: &[Option<DynamicPropertyKind>],
) -> Result<DynamicPropertyKind, ExpressionPrepareError> {
    let node = &declaration.nodes[index];
    let child = |reference: usize| kinds[reference].expect("dependency validated first");
    let kind = match node {
        ExpressionNode::Input(slot) => {
            declaration
                .inputs
                .get(*slot)
                .ok_or(ExpressionPrepareError::InvalidReference)?
                .kind
        }
        ExpressionNode::Constant(value) => {
            let kind = value.kind();
            if !supported(kind) {
                return Err(ExpressionPrepareError::UnsupportedType);
            }
            if value.validate().is_err() {
                return Err(ExpressionPrepareError::InvalidConstant);
            }
            kind
        }
        ExpressionNode::Unary {
            operator,
            operand,
        } => {
            let kind = child(*operand);
            match operator {
                UnaryOperator::Negate | UnaryOperator::Absolute if signed_numeric(kind) => kind,
                UnaryOperator::Not if kind == DynamicPropertyKind::Bool => kind,
                UnaryOperator::Length if kind == DynamicPropertyKind::Text => {
                    DynamicPropertyKind::U32
                }
                _ => return Err(ExpressionPrepareError::WrongType),
            }
        }
        ExpressionNode::Binary {
            operator,
            left,
            right,
        } => {
            let a = child(*left);
            let b = child(*right);
            if a != b {
                return Err(ExpressionPrepareError::WrongType);
            }
            match operator {
                BinaryOperator::Add
                | BinaryOperator::Subtract
                | BinaryOperator::Multiply
                | BinaryOperator::Divide
                | BinaryOperator::Minimum
                | BinaryOperator::Maximum
                    if numeric(a) =>
                {
                    a
                }
                BinaryOperator::Equal => DynamicPropertyKind::Bool,
                BinaryOperator::Less | BinaryOperator::Greater if scalar_numeric(a) => {
                    DynamicPropertyKind::Bool
                }
                BinaryOperator::And | BinaryOperator::Or if a == DynamicPropertyKind::Bool => {
                    DynamicPropertyKind::Bool
                }
                _ => return Err(ExpressionPrepareError::WrongType),
            }
        }
        ExpressionNode::Clamp {
            value,
            minimum,
            maximum,
        } => {
            let a = child(*value);
            let b = child(*minimum);
            let c = child(*maximum);
            if a != b || a != c || !numeric(a) {
                return Err(ExpressionPrepareError::WrongType);
            }
            a
        }
        ExpressionNode::Ternary {
            condition,
            then_node,
            else_node,
        } => {
            let condition_kind = child(*condition);
            let true_kind = child(*then_node);
            let false_kind = child(*else_node);
            if condition_kind != DynamicPropertyKind::Bool || true_kind != false_kind {
                return Err(ExpressionPrepareError::WrongType);
            }
            true_kind
        }
        ExpressionNode::Fallback {
            value,
            replacement,
        } => {
            let a = child(*value);
            let b = child(*replacement);
            if a != b {
                return Err(ExpressionPrepareError::WrongType);
            }
            a
        }
    };
    Ok(kind)
}

pub(super) const MAX_ITEMS: usize = 65_536;
const MAX_DEPTH: usize = 256;

impl PreparedExpression {
    /// Validate every declared node and compile the output to bounded flat instructions.
    /// Inputs remain indexed bindings owned by the consumer. Clones share immutable
    /// instructions and input declarations, and accept scratch from the same preparation.
    pub fn prepare(declaration: &ExpressionDeclaration) -> Result<Self, ExpressionPrepareError> {
        let (output_kind, operation_count) = validate_declaration(declaration)?;
        let (instructions, slots, output) =
            super::compilation::compile(declaration, operation_count);

        Ok(Self {
            identity: Arc::new(()),
            inputs: declaration.inputs.clone().into(),
            instructions: instructions.into(),
            slots,
            output,
            output_kind,
        })
    }

    /// Prepared input names and exact types in slot order; no evaluation-time lookup.
    pub fn input_slots(&self) -> &[ExpressionInput] {
        &self.inputs
    }

    /// Exact core type produced by valid evaluations.
    pub fn output_kind(&self) -> DynamicPropertyKind {
        self.output_kind
    }

    /// Flat instruction count, including branch/copy/jump instructions and shared occurrences.
    pub fn operation_count(&self) -> usize {
        self.instructions.len()
    }

    /// Allocate independent fixed-capacity intermediate results for one consumer.
    /// Create scratch outside repeated evaluation; a cloned plan accepts this same scratch.
    pub fn scratch(&self) -> ExpressionScratch {
        ExpressionScratch {
            identity: Arc::clone(&self.identity),
            results: vec![ExpressionResult::Invalid(ExpressionInvalid::Calculation); self.slots],
        }
    }
}

// The declaration codec needs the same checks without building a plan.
pub(super) fn validate_declaration(
    declaration: &ExpressionDeclaration,
) -> Result<(DynamicPropertyKind, usize), ExpressionPrepareError> {
    let mut validation = Validation::new(declaration)?;
    while validation.step()?.is_some() {}
    validation.output()
}

pub(super) async fn validate_declaration_async(
    declaration: &ExpressionDeclaration,
) -> Result<(DynamicPropertyKind, usize), ExpressionPrepareError> {
    let mut validation = Validation::new(declaration)?;
    let mut budget = crate::services::asset_management::decode::DecodeBudget::default();
    while let Some(bytes) = validation.step()? {
        budget.advance(bytes).await;
    }
    validation.output()
}

/// One iterative dependency walk. Both entry points check every node, including
/// unused nodes, and only retain the output type and expanded instruction count.
struct Validation<'a> {
    declaration: &'a ExpressionDeclaration,
    names: HashSet<&'a str>,
    root: usize,
    stack: Vec<(usize, usize)>,
    kinds: Vec<Option<DynamicPropertyKind>>,
    visiting: Vec<bool>,
    heights: Vec<usize>,
    operations: Vec<usize>,
}

impl<'a> Validation<'a> {
    fn new(declaration: &'a ExpressionDeclaration) -> Result<Self, ExpressionPrepareError> {
        let count = declaration.nodes.len();
        if declaration.inputs.len() > MAX_ITEMS || count > MAX_ITEMS {
            return Err(ExpressionPrepareError::TooComplex);
        }

        Ok(Self {
            declaration,
            names: HashSet::new(),
            root: 0,
            stack: Vec::new(),
            kinds: vec![None; count],
            visiting: vec![false; count],
            heights: vec![0; count],
            operations: vec![0; count],
        })
    }

    /// Process one name, root or dependency edge. The byte count lets the
    /// cooperative driver budget long names as well as record counts.
    fn step(&mut self) -> Result<Option<usize>, ExpressionPrepareError> {
        let declaration = self.declaration;
        if let Some(input) = declaration.inputs.get(self.names.len()) {
            if input.name.is_empty() {
                return Err(ExpressionPrepareError::EmptyInputName);
            }
            if !self.names.insert(input.name.as_str()) {
                return Err(ExpressionPrepareError::DuplicateInputName);
            }
            if !supported(input.kind) {
                return Err(ExpressionPrepareError::UnsupportedType);
            }
            return Ok(Some(input.name.len()));
        }

        let count = declaration.nodes.len();
        let Some(&mut (index, ref mut cursor)) = self.stack.last_mut() else {
            if declaration.output >= count {
                return Err(ExpressionPrepareError::InvalidReference);
            }
            if self.root == count {
                return Ok(None);
            }
            if self.kinds[self.root].is_none() {
                self.visiting[self.root] = true;
                self.stack.push((self.root, 0));
            }
            self.root += 1;
            return Ok(Some(0));
        };

        let node = &declaration.nodes[index];
        let children = node.children();
        if let Some(child) = children.get(*cursor).copied().flatten() {
            *cursor += 1;
            if child >= count {
                return Err(ExpressionPrepareError::InvalidReference);
            }
            if self.visiting[child] {
                return Err(ExpressionPrepareError::Cycle);
            }
            if self.kinds[child].is_none() {
                if self.stack.len() >= MAX_DEPTH {
                    return Err(ExpressionPrepareError::TooComplex);
                }
                self.visiting[child] = true;
                self.stack.push((child, 0));
            }
            return Ok(Some(0));
        }

        // Cached children can conceal long paths when declaration order matches dependencies.
        let height = 1 + children
            .iter()
            .flatten()
            .map(|&i| self.heights[i])
            .max()
            .unwrap_or(0);
        if height > MAX_DEPTH {
            return Err(ExpressionPrepareError::TooComplex);
        }
        self.heights[index] = height;
        self.kinds[index] = Some(check_type(declaration, index, &self.kinds)?);

        // Each occurrence expands, including lazy branches. Saturate before
        // allocating instructions, even for an exponentially shared DAG.
        self.operations[index] = children
            .iter()
            .flatten()
            .fold(node.own_operation_count(), |total, &i| {
                (total + self.operations[i]).min(MAX_ITEMS + 1)
            });
        self.visiting[index] = false;
        self.stack.pop();
        Ok(Some(0))
    }

    fn output(self) -> Result<(DynamicPropertyKind, usize), ExpressionPrepareError> {
        let index = self.declaration.output;
        let count = self.operations[index];
        if count > MAX_ITEMS {
            return Err(ExpressionPrepareError::TooComplex);
        }
        Ok((self.kinds[index].expect("output validated"), count))
    }
}

impl PreparedExpression {
    /// Validate and compile a complete private graph without monopolizing a Host task.
    pub async fn prepare_async(
        declaration: &ExpressionDeclaration,
    ) -> Result<Self, ExpressionPrepareError> {
        let (output_kind, operation_count) = validate_declaration_async(declaration).await?;
        let (instructions, slots, output) =
            super::compilation::compile_async(declaration, operation_count).await;
        let mut inputs = Vec::with_capacity(declaration.inputs.len());
        let mut budget = crate::services::asset_management::decode::DecodeBudget::default();
        for input in &declaration.inputs {
            inputs.push(input.clone());
            budget.advance(input.name.len()).await;
        }
        Ok(Self {
            identity: Arc::new(()),
            inputs: inputs.into(),
            instructions: instructions.into(),
            slots,
            output,
            output_kind,
        })
    }
}

#[cfg(test)]
#[path = "preparation_tests.rs"]
mod tests;
