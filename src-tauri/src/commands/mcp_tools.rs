//! 命令层分组：mcp_tools（MCP RPC/工具执行，由 lib.rs 拆分）。

mod rpc;
pub(crate) use rpc::*;
mod resources;
pub(crate) use resources::*;
mod tools;
pub(crate) use tools::*;
mod call;
pub(crate) use call::*;
