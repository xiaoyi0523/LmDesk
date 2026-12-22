//! ClickHouse 原生协议 mock 服务器测试：真跑 TCP 握手/查询/元数据/
//! INSERT sample block/异常包，验证 native 客户端协议实现。
//! （无真 ClickHouse 服务器时的协议单测；真机联调仍待环境。）

use std::sync::{Arc, Mutex};

use lm_db::{ConnectionParams, DbDriver};
use lm_driver_clickhouse::native::{
    read_block, write_block, write_string, write_varuint, Block, Reader, CLIENT_REVISION,
};
use lm_driver_clickhouse::ClickhouseDriver;
use serde_json::json;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;

#[derive(Default)]
struct Recorded {
    database: String,
    user: String,
    queries: Vec<String>,
    inserted: Vec<Vec<serde_json::Value>>,
}

async fn read_client_hello(reader: &mut Reader, recorded: &Arc<Mutex<Recorded>>) {
    assert_eq!(reader.read_varuint().await.unwrap(), 0, "ClientHello");
    let _client_name = reader.read_string().await.unwrap();
    let _major = reader.read_varuint().await.unwrap();
    let _minor = reader.read_varuint().await.unwrap();
    let revision = reader.read_varuint().await.unwrap();
    assert_eq!(revision, CLIENT_REVISION);
    let database = reader.read_string().await.unwrap();
    let user = reader.read_string().await.unwrap();
    let _password = reader.read_string().await.unwrap();
    let mut guard = recorded.lock().unwrap();
    guard.database = database;
    guard.user = user;
}

async fn send_server_hello(writer: &mut tokio::net::tcp::OwnedWriteHalf) {
    let mut out = Vec::new();
    write_varuint(&mut out, 0); // ServerHello
    write_string(&mut out, "ClickHouse");
    write_varuint(&mut out, 24);
    write_varuint(&mut out, 8);
    write_varuint(&mut out, CLIENT_REVISION);
    write_string(&mut out, "UTC"); // timezone
    write_string(&mut out, "mock-server"); // display_name
    write_varuint(&mut out, 1); // version_patch
    writer.write_all(&out).await.unwrap();
}

async fn read_query_packet(reader: &mut Reader) -> String {
    let _query_id = reader.read_string().await.unwrap();
    // ClientInfo
    let _query_kind = reader.read_u8().await.unwrap();
    let _initial_user = reader.read_string().await.unwrap();
    let _initial_query_id = reader.read_string().await.unwrap();
    let _initial_address = reader.read_string().await.unwrap();
    let _interface = reader.read_u8().await.unwrap();
    let _os_user = reader.read_string().await.unwrap();
    let _hostname = reader.read_string().await.unwrap();
    let _client_name = reader.read_string().await.unwrap();
    let _major = reader.read_varuint().await.unwrap();
    let _minor = reader.read_varuint().await.unwrap();
    let _revision = reader.read_varuint().await.unwrap();
    let _quota = reader.read_string().await.unwrap();
    let _distributed_depth = reader.read_varuint().await.unwrap();
    let _client_version_patch = reader.read_varuint().await.unwrap();
    let _opentelemetry = reader.read_u8().await.unwrap();
    // Settings: name flags value ... 空名结束
    loop {
        let name = reader.read_string().await.unwrap();
        if name.is_empty() {
            break;
        }
        let _flags = reader.read_varuint().await.unwrap();
        let _value = reader.read_string().await.unwrap();
    }
    let _secret = reader.read_string().await.unwrap();
    let _stage = reader.read_varuint().await.unwrap();
    let _compression = reader.read_varuint().await.unwrap();
    reader.read_string().await.unwrap()
}

async fn read_data_packet(reader: &mut Reader) -> Block {
    assert_eq!(reader.read_varuint().await.unwrap(), 2, "Client Data");
    let _table = reader.read_string().await.unwrap();
    read_block(reader).await.unwrap()
}

async fn send_data_block(writer: &mut tokio::net::tcp::OwnedWriteHalf, block: &Block) {
    let mut out = Vec::new();
    write_varuint(&mut out, 1); // Server Data
    write_string(&mut out, "");
    write_block(&mut out, block).unwrap();
    writer.write_all(&out).await.unwrap();
}

async fn send_eos(writer: &mut tokio::net::tcp::OwnedWriteHalf) {
    let mut out = Vec::new();
    write_varuint(&mut out, 5); // EndOfStream
    writer.write_all(&out).await.unwrap();
}

fn block(columns: Vec<(&str, &str)>, rows: Vec<Vec<serde_json::Value>>) -> Block {
    Block {
        columns: columns
            .into_iter()
            .map(|(n, t)| (n.to_string(), t.to_string()))
            .collect(),
        rows,
    }
}

async fn start_mock() -> (u16, Arc<Mutex<Recorded>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let recorded = Arc::new(Mutex::new(Recorded::default()));
    let recorded2 = recorded.clone();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let recorded = recorded2.clone();
            tokio::spawn(async move {
                let (read_half, mut writer) = stream.into_split();
                let mut reader = Reader::new(Box::pin(read_half));
                read_client_hello(&mut reader, &recorded).await;
                send_server_hello(&mut writer).await;
                loop {
                    let packet = match reader.read_varuint().await {
                        Ok(packet) => packet,
                        Err(_) => return,
                    };
                    match packet {
                        4 => {
                            // Ping -> Pong
                            let mut out = Vec::new();
                            write_varuint(&mut out, 4);
                            if writer.write_all(&out).await.is_err() {
                                return;
                            }
                        }
                        1 => {
                            let sql = read_query_packet(&mut reader).await;
                            recorded.lock().unwrap().queries.push(sql.clone());
                            if sql.to_ascii_uppercase().starts_with("INSERT") {
                                // 查询包后先收空 Data 块（结束外部数据），再回 sample block
                                let _empty = read_data_packet(&mut reader).await;
                                // sample block
                                send_data_block(
                                    &mut writer,
                                    &block(
                                        vec![("id", "UInt64"), ("name", "String")],
                                        vec![],
                                    ),
                                )
                                .await;
                                loop {
                                    let data = read_data_packet(&mut reader).await;
                                    if data.rows.is_empty() && data.columns.is_empty() {
                                        break;
                                    }
                                    recorded
                                        .lock()
                                        .unwrap()
                                        .inserted
                                        .extend(data.rows);
                                }
                                // Progress: read_rows/read_bytes/total/written_rows/written_bytes
                                let mut out = Vec::new();
                                write_varuint(&mut out, 3);
                                write_varuint(&mut out, 0);
                                write_varuint(&mut out, 0);
                                write_varuint(&mut out, 0);
                                write_varuint(&mut out, 2);
                                write_varuint(&mut out, 32);
                                writer.write_all(&out).await.unwrap();
                                send_eos(&mut writer).await;
                                continue;
                            }
                            // 非 INSERT：读空 Data 块
                            let _empty = read_data_packet(&mut reader).await;
                            if sql.contains("system.databases") {
                                send_data_block(
                                    &mut writer,
                                    &block(
                                        vec![("name", "String")],
                                        vec![vec![json!("app")]],
                                    ),
                                )
                                .await;
                            } else if sql.contains("system.tables") {
                                send_data_block(
                                    &mut writer,
                                    &block(
                                        vec![
                                            ("database", "String"),
                                            ("name", "String"),
                                            ("engine", "String"),
                                        ],
                                        vec![vec![
                                            json!("app"),
                                            json!("events"),
                                            json!("MergeTree"),
                                        ]],
                                    ),
                                )
                                .await;
                            } else if sql.contains("system.columns") {
                                send_data_block(
                                    &mut writer,
                                    &block(
                                        vec![
                                            ("database", "String"),
                                            ("table", "String"),
                                            ("name", "String"),
                                        ],
                                        vec![
                                            vec![json!("app"), json!("events"), json!("id")],
                                            vec![json!("app"), json!("events"), json!("name")],
                                        ],
                                    ),
                                )
                                .await;
                            } else if sql.contains("count()") {
                                send_data_block(
                                    &mut writer,
                                    &block(vec![("c", "UInt64")], vec![vec![json!(2)]]),
                                )
                                .await;
                            } else if sql.contains("FROM `app`.`events`") {
                                send_data_block(
                                    &mut writer,
                                    &block(
                                        vec![
                                            ("id", "UInt64"),
                                            ("name", "Nullable(String)"),
                                            ("tags", "Array(String)"),
                                            ("kind", "LowCardinality(String)"),
                                            ("amount", "Decimal(10, 2)"),
                                            ("created", "DateTime"),
                                        ],
                                        vec![
                                            vec![
                                                json!(1),
                                                json!("alice"),
                                                json!(["x", "y"]),
                                                json!("red"),
                                                json!("123.45"),
                                                json!("2024-01-01 00:00:00"),
                                            ],
                                            vec![
                                                json!(2),
                                                serde_json::Value::Null,
                                                json!([]),
                                                json!("red"),
                                                json!("-0.05"),
                                                json!("2024-01-02 03:04:05"),
                                            ],
                                        ],
                                    ),
                                )
                                .await;
                            } else if sql.contains("BOOM") {
                                // Exception 包
                                let mut out = Vec::new();
                                write_varuint(&mut out, 2);
                                out.extend_from_slice(&47i32.to_le_bytes());
                                write_string(&mut out, "DB::Exception");
                                write_string(&mut out, "Unknown table BOOM");
                                write_string(&mut out, "stack");
                                out.push(0);
                                writer.write_all(&out).await.unwrap();
                                continue;
                            } else {
                                send_data_block(
                                    &mut writer,
                                    &block(vec![("1", "UInt8")], vec![vec![json!(1)]]),
                                )
                                .await;
                            }
                            send_eos(&mut writer).await;
                        }
                        other => panic!("mock 收到未知客户端包 {other}"),
                    }
                }
            });
        }
    });
    (port, recorded)
}

fn native_params(port: u16) -> ConnectionParams {
    ConnectionParams {
        host: Some("127.0.0.1".into()),
        port: Some(port),
        username: Some("default".into()),
        database: Some("app".into()),
        extra: json!({ "protocol": "native" }),
        ..Default::default()
    }
}

#[tokio::test]
async fn native_protocol_full_path() {
    let (port, recorded) = start_mock().await;
    let params = native_params(port);

    // 测试连接（Ping + SELECT 1）
    ClickhouseDriver.test_connection(&params).await.unwrap();
    {
        let guard = recorded.lock().unwrap();
        assert_eq!(guard.database, "app");
        assert_eq!(guard.user, "default");
    }

    // 元数据树（原生三查询同一会话）
    let tree = ClickhouseDriver.metadata_tree(&params).await.unwrap();
    assert_eq!(tree.len(), 1);
    assert_eq!(tree[0].name, "app");
    assert_eq!(tree[0].children[0].name, "events");
    assert_eq!(tree[0].children[0].children.len(), 2);

    // 表分页（count + 数据，含 Nullable/Array/LowCardinality/Decimal/DateTime）
    let page = ClickhouseDriver
        .table_page(&params, Some("app"), "events", 1, 50)
        .await
        .unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.rows.len(), 2);
    assert_eq!(page.rows[0][1], json!("alice"));
    assert_eq!(page.rows[0][2], json!(["x", "y"]));
    assert_eq!(page.rows[0][3], json!("red"));
    assert_eq!(page.rows[0][4], json!("123.45"));
    assert_eq!(page.rows[1][1], serde_json::Value::Null);
    assert_eq!(page.rows[1][4], json!("-0.05"));

    // INSERT VALUES 经 sample block 回送
    let results = ClickhouseDriver
        .execute(
            &params,
            "INSERT INTO app.events (id, name) VALUES (1, 'alice'), (2, 'bob')",
        )
        .await
        .unwrap();
    assert_eq!(results[0].affected, 2);
    {
        let guard = recorded.lock().unwrap();
        assert_eq!(
            guard.inserted,
            vec![
                vec![json!(1), json!("alice")],
                vec![json!(2), json!("bob")]
            ]
        );
    }

    // 异常包透传
    let err = ClickhouseDriver
        .execute(&params, "SELECT * FROM BOOM")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("Unknown table BOOM"), "{err}");
}

#[tokio::test]
async fn native_unreachable_explicit_is_connection_error() {
    // 显式 native 不回退 HTTP，不可达直接连接错误
    let params = native_params(59992);
    let err = ClickhouseDriver.test_connection(&params).await.unwrap_err();
    assert!(
        matches!(err, lm_db::DbError::Connection(_)),
        "实际: {err:?}"
    );
}
