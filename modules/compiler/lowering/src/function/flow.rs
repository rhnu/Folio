//! A block is opened once and transferred to MIR only after its outgoing edge is known.
use folio_mir::{BasicBlock, BlockId, Instruction, Op, Terminator};
use folio_source::SourceSpan;

#[derive(Default)]
pub(super) struct Flow {
    blocks: Vec<Option<BasicBlock>>,
    current: Option<BlockId>,
    instructions: Vec<Instruction>,
}

impl Flow {
    pub(super) fn is_open(&self) -> bool { self.current.is_some() }

    pub(super) fn reserve(&mut self) -> BlockId {
        let id = BlockId(self.blocks.len());
        self.blocks.push(None);
        id
    }

    pub(super) fn enter(&mut self, id: BlockId) {
        debug_assert!(self.current.is_none() && self.blocks[id.0].is_none());
        self.current = Some(id);
    }

    pub(super) fn emit(&mut self, op: Op, source: SourceSpan) {
        debug_assert!(self.is_open());
        self.instructions.push(Instruction { op, source });
    }

    pub(super) fn terminate(&mut self, terminator: Terminator, source: SourceSpan) {
        let id = self
            .current
            .take()
            .expect("only an open block can transfer control");
        self.blocks[id.0] = Some(BasicBlock {
            instructions: std::mem::take(&mut self.instructions),
            terminator,
            source,
        });
    }

    /// A loop can reuse an empty entry. Earlier statements must execute only once.
    pub(super) fn loop_header(&mut self, source: SourceSpan) -> BlockId {
        if self.instructions.is_empty()
            && let Some(id) = self.current
        {
            return id;
        }
        let header = self.reserve();
        self.terminate(Terminator::Goto(header), source);
        self.enter(header);
        header
    }

    pub(super) fn finish(self) -> Option<Vec<BasicBlock>> { self.blocks.into_iter().collect() }
}
