//! 测试共用假驱动与小工具。

use super::*;
pub(crate) use crate::{TablePage, TreeNode};
pub(crate) use serde_json::json;
pub(crate) use std::collections::VecDeque;
pub(crate) use std::future::Future;
pub(crate) use std::sync::{Arc, Mutex};
pub(crate) use std::task::{Context, Poll, Wake, Waker};

pub(crate) fn block_on<F: Future>(future: F) -> F::Output {
    struct NoopWaker;
    impl Wake for NoopWaker {
        fn wake(self: Arc<Self>) {}
    }
    let waker = Waker::from(Arc::new(NoopWaker));
    let mut cx = Context::from_waker(&waker);
    let mut future = Box::pin(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

pub(crate) fn col(name: &str, data_type: &str) -> ColumnSchema {
    ColumnSchema::new(name, data_type)
}

pub(crate) fn pk_col(name: &str, data_type: &str) -> ColumnSchema {
    ColumnSchema {
        nullable: false,
        primary_key: true,
        ..ColumnSchema::new(name, data_type)
    }
}

pub(crate) fn table(name: &str, columns: Vec<ColumnSchema>) -> TableSchema {
    TableSchema {
        name: name.to_string(),
        columns,
        ..Default::default()
    }
}

pub(crate) fn schema_info(database: &str, tables: Vec<TableSchema>) -> SchemaInfo {
    SchemaInfo {
        database: database.to_string(),
        tables,
        logical_relations: Vec::new(),
    }
}

pub(crate) fn categories(items: &[SyncItem]) -> Vec<&str> {
    items.iter().map(|i| i.category.as_str()).collect()
}
