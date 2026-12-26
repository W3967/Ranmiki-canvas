// P002 数据层验收测试
//
// 覆盖用户要求的三项证据：
//   1. 建板/删板/备份往返一致性
//   2. 杀进程重开数据完整（用"关连接再新开"等价模拟进程重启）
//   3. 迁移前后表结构 diff
use ranmiki_canvas_lib::backup;
use ranmiki_canvas_lib::board_io;
use ranmiki_canvas_lib::db::{self, CanvasEdge, CanvasGroup, CanvasNode, ChatMessage, Db, GenTask};
use ranmiki_canvas_lib::preset;
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

fn tmp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("star-canvas-test-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn sample_node(board_id: &str, id: &str, title: &str) -> CanvasNode {
    CanvasNode {
        id: id.into(),
        board_id: board_id.into(),
        kind: "image".into(),
        title: title.into(),
        body: String::new(),
        status: Some("baseline".into()),
        x: 10.5,
        y: 20.25,
        w: 260.0,
        h: 294.0,
        z: 3,
        preset_key: Some("s1".into()),
        image_blob_key: Some(format!("{board_id}/{id}.png")),
        thumb_blob_key: Some(format!("{board_id}/thumb/{id}.webp")),
        orig_filename: Some("S1_half.png".into()),
        mime: Some("image/png".into()),
        natural_w: Some(1024),
        natural_h: Some(1024),
        group_id: None,
        stack_id: None,
        stack_order: 0,
        locked: false,
        pin_color: Some("#f2c572".into()),
        task_id: None,
        prompt: None,
        ratio: None,
        ref_node_ids: vec!["ref-a".into(), "ref-b".into()],
        checklist: Some(serde_json::json!({"银白渐变紫发": "pass"})),
        duration_sec: None,
        poster_blob_key: None,
        generated_at: None,
    }
}

/// 迁移：空库打开后应到最新版本，表齐全，字段数符合设计。
#[test]
fn migration_creates_six_tables_with_expected_columns() {
    let dir = tmp_dir("migrate");
    let database = Db::open(&dir).unwrap();

    assert_eq!(
        database.schema_version().unwrap(),
        6,
        "应迁移到 v6（P027 给任务加了远端任务号）"
    );

    let conn = database.lock();
    let expected = [
        ("boards", 5),
        ("nodes", 31),
        ("edges", 5),
        ("groups", 9),
        ("tasks", 20),
        ("messages", 8),
        ("assets", 10),
        ("templates", 7),
    ];
    for (table, want_cols) in expected {
        let cols: i64 = conn
            .query_row(
                &format!("SELECT COUNT(*) FROM pragma_table_info('{table}')"),
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(cols, want_cols, "{table} 字段数不符");
    }

    // 索引与外键开关
    let fk: i64 = conn
        .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
        .unwrap();
    assert_eq!(fk, 1, "外键必须开启，删板才能级联");
}

/// 建板 → 写节点/连线/分组 → 读回 → 删板级联清空。
#[test]
fn board_create_read_delete_cascade() {
    let dir = tmp_dir("crud");
    let database = Db::open(&dir).unwrap();
    let board = {
        let conn = database.lock();
        db::create_board(&conn, "board-1", "兰未晞 · 设定与星空裙", 1000).unwrap()
    };
    assert_eq!(board.title, "兰未晞 · 设定与星空裙");

    {
        let conn = database.lock();
        let n1 = sample_node("board-1", "n1", "S1 半身主图");
        let n2 = sample_node("board-1", "n2", "S2 全身");
        db::upsert_node(&conn, &n1).unwrap();
        db::upsert_node(&conn, &n2).unwrap();
        db::upsert_edge(
            &conn,
            &CanvasEdge {
                id: "e1".into(),
                board_id: "board-1".into(),
                from_id: "n1".into(),
                to_id: "n2".into(),
                label: "参考".into(),
            },
        )
        .unwrap();
        db::upsert_group(
            &conn,
            &CanvasGroup {
                id: "g1".into(),
                board_id: "board-1".into(),
                title: "基准与锁定".into(),
                color: "#f2c572".into(),
                x: 0.0,
                y: 0.0,
                w: 400.0,
                h: 854.0,
                items: vec!["n1".into(), "n2".into()],
            },
        )
        .unwrap();
    }

    {
        let conn = database.lock();
        let data = db::get_board_data(&conn, "board-1").unwrap();
        assert_eq!(data.nodes.len(), 2);
        assert_eq!(data.edges.len(), 1);
        assert_eq!(data.groups.len(), 1);
        // JSON 字段往返
        assert_eq!(data.nodes[0].ref_node_ids, vec!["ref-a", "ref-b"]);
        assert_eq!(
            data.nodes[0].checklist.as_ref().unwrap()["银白渐变紫发"],
            "pass"
        );
        assert_eq!(data.nodes[0].x, 10.5);
        assert!(data.nodes[0].pin_color.is_some());
    }

    {
        let conn = database.lock();
        // 最后一张不能删，先留一块空板，再验证删 board-1 会级联清掉它的子表。
        db::create_board(&conn, "keeper", "留一张", 1).unwrap();
        db::delete_board(&conn, "board-1").unwrap();
        // 级联：子表全空
        let nodes: i64 = conn
            .query_row("SELECT COUNT(*) FROM nodes", [], |r| r.get(0))
            .unwrap();
        let edges: i64 = conn
            .query_row("SELECT COUNT(*) FROM edges", [], |r| r.get(0))
            .unwrap();
        let groups: i64 = conn
            .query_row("SELECT COUNT(*) FROM groups", [], |r| r.get(0))
            .unwrap();
        assert_eq!((nodes, edges, groups), (0, 0, 0), "删板必须级联清空子表");
    }
}

/// 杀进程重开：关掉连接、重新 open，数据和 schema 版本都在。
#[test]
fn reopen_after_restart_keeps_data() {
    let dir = tmp_dir("restart");
    {
        let database = Db::open(&dir).unwrap();
        let conn = database.lock();
        db::create_board(&conn, "board-r", "重启测试", 2000).unwrap();
        db::upsert_node(&conn, &sample_node("board-r", "nr", "S1")).unwrap();
    } // 连接在这里 drop，等价于杀进程

    let database = Db::open(&dir).unwrap();
    // 注意顺序：schema_version() 内部会 lock()，必须先查完再拿 conn，
    // 否则同一线程对 std::sync::Mutex 重入 lock = 死锁（P002 第一次跑就挂在这）。
    assert_eq!(database.schema_version().unwrap(), 6);
    let conn = database.lock();
    let data = db::get_board_data(&conn, "board-r").unwrap();
    assert_eq!(data.board.title, "重启测试");
    assert_eq!(data.nodes.len(), 1);
    assert_eq!(data.nodes[0].title, "S1");
}

/// 备份往返：导出 → 清空 → 导入 → 数据逐字段一致；含媒体文件时也一致。
#[test]
fn backup_roundtrip_is_lossless() {
    let dir = tmp_dir("backup");
    let database = Db::open(&dir).unwrap();

    // 造数据 + 媒体文件
    {
        let conn = database.lock();
        db::create_board(&conn, "b1", "备份板", 3000).unwrap();
        let mut node = sample_node("b1", "bn1", "S1 基准");
        node.ref_node_ids = vec![];
        node.checklist = Some(serde_json::json!({"紫罗兰星芒瞳": "pass", "面部无痣": "na"}));
        db::upsert_node(&conn, &node).unwrap();
    }
    let media_dir = database.data_dir.join("media").join("b1");
    fs::create_dir_all(media_dir.join("thumb")).unwrap();
    fs::write(media_dir.join("bn1.png"), b"PNGDATA-0123456789").unwrap();
    fs::write(media_dir.join("thumb").join("bn1.webp"), b"WEBP-0123").unwrap();

    let before = {
        let conn = database.lock();
        db::get_board_data(&conn, "b1").unwrap()
    };

    let zip_path = dir.join("backup.zip");
    let info = backup::export(&database, &zip_path, 4000).unwrap();
    assert!(info.bytes > 0);
    assert!(zip_path.exists());

    // 删掉备份板（系统必须还留一张，所以先放一块空板）
    {
        let conn = database.lock();
        db::create_board(&conn, "keeper", "留一张", 1).unwrap();
        db::delete_board(&conn, "b1").unwrap();
    }
    fs::remove_dir_all(database.data_dir.join("media")).unwrap();
    assert_eq!(db::list_boards(&database.lock()).unwrap().len(), 1);

    // 导入
    backup::import(&database, &zip_path, 5000).unwrap();

    let after = {
        let conn = database.lock();
        db::get_board_data(&conn, "b1").unwrap()
    };
    assert_eq!(after.board.title, before.board.title);
    assert_eq!(after.nodes.len(), before.nodes.len());
    assert_eq!(after.nodes[0].title, before.nodes[0].title);
    assert_eq!(after.nodes[0].checklist, before.nodes[0].checklist);
    assert_eq!(after.nodes[0].status, before.nodes[0].status);

    // 媒体文件也要回来
    let png = database.data_dir.join("media").join("b1").join("bn1.png");
    let webp = database
        .data_dir
        .join("media")
        .join("b1")
        .join("thumb")
        .join("bn1.webp");
    assert_eq!(fs::read(png).unwrap(), b"PNGDATA-0123456789");
    assert_eq!(fs::read(webp).unwrap(), b"WEBP-0123");
}

/// 恶意备份包：zip 里带 `../` 越界路径必须被拒（且不写穿目录）。
#[test]
fn import_rejects_path_traversal() {
    let dir = tmp_dir("zip-slip");
    let database = Db::open(&dir).unwrap();

    let evil = dir.join("evil.zip");
    {
        use std::io::Write;
        let file = fs::File::create(&evil).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("../escape.txt", opts).unwrap();
        zip.write_all(b"pwned").unwrap();
        zip.start_file("star-canvas.sqlite3", opts).unwrap();
        zip.write_all(b"not-a-db").unwrap();
        zip.finish().unwrap();
    }

    let err = backup::import(&database, &evil, 6000).unwrap_err();
    assert!(!err.is_empty(), "必须报错");
    assert!(
        !dir.join("..").join("escape.txt").exists(),
        "越界文件不能被写出"
    );
}

/// 导入留底目录只保留最近 3 份。
#[test]
fn rollback_dirs_kept_at_most_three() {
    fn count(d: &std::path::Path) -> usize {
        fs::read_dir(d)
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("backup-before-import-")
            })
            .count()
    }
    let dir = tmp_dir("prune");
    for i in 0..5 {
        fs::create_dir_all(dir.join(format!("backup-before-import-{}", 1000 + i))).unwrap();
        // 拉开 mtime，prune 是按修改时间排序的
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    assert_eq!(count(&dir), 5);
    ranmiki_canvas_lib::backup::prune_rollbacks(&dir, 3);
    assert_eq!(count(&dir), 3, "应只保留最近 3 份留底");
}

/// 撤销快照**不带 boardId**（前端 snapshotOf 的形状），restore 必须能接受。
/// 这是 P004 实测抓到的真 bug：缺 boardId 时反序列化失败，撤销整块失效。
#[test]
fn restore_board_accepts_snapshot_without_board_id() {
    let dir = tmp_dir("restore-noid");
    let database = Db::open(&dir).unwrap();
    let board_id = "b-restore";
    {
        let conn = database.lock();
        db::create_board(&conn, board_id, "撤销测试", 1000).unwrap();
        db::upsert_node(&conn, &sample_node(board_id, "r1", "节点1")).unwrap();
        db::upsert_node(&conn, &sample_node(board_id, "r2", "节点2")).unwrap();
        db::upsert_group(
            &conn,
            &CanvasGroup {
                id: "rg".into(),
                board_id: board_id.into(),
                title: "组".into(),
                color: "#9b8cf2".into(),
                x: 0.0,
                y: 0.0,
                w: 10.0,
                h: 10.0,
                items: vec!["r1".into()],
            },
        )
        .unwrap();
    }

    // 模拟前端快照：**没有 boardId 字段**
    let snapshot = serde_json::json!({
        "nodes": [
            {"id":"r1","kind":"image","title":"节点1","body":"","status":null,
             "x":1.0,"y":2.0,"w":3.0,"h":4.0,"z":1,
             "presetKey":null,"imageBlobKey":null,"thumbBlobKey":null,
             "origFilename":null,"mime":null,"naturalW":null,"naturalH":null,
             "groupId":null,"stackId":null,"stackOrder":0,"locked":false,
             "pinColor":null,"taskId":null,"prompt":null,"ratio":null,
             "refNodeIds":[],"checklist":null,"durationSec":null,
             "posterBlobKey":null,"generatedAt":null}
        ],
        "edges": [],
        "groups": []
    });

    let conn = database.lock();
    db::restore_board(&conn, board_id, &snapshot).expect("不带 boardId 的快照必须能恢复");
    let data = db::get_board_data(&conn, board_id).unwrap();
    assert_eq!(data.nodes.len(), 1, "快照里只剩 1 个节点");
    assert_eq!(data.nodes[0].title, "节点1");
    assert_eq!(data.nodes[0].board_id, board_id, "boardId 应由入参补上");
    assert_eq!(data.groups.len(), 0, "快照里没有分组，应被清空");
}

/// 媒体 GC：删节点把未引用的媒体移进回收站；撤销恢复再把它们搬回来。
/// 这两个要求必须同时成立，所以测试把它们串在一条链上验。
#[test]
fn gc_trashes_media_on_delete_and_restores_on_undo() {
    use ranmiki_canvas_lib::gc;

    let dir = tmp_dir("gc");
    let database = Db::open(&dir).unwrap();
    let board_id = "board-gc";

    {
        let conn = database.lock();
        db::create_board(&conn, board_id, "GC 测试", 1000).unwrap();
    }

    // 真实媒体文件
    let media_dir = database.data_dir.join("media").join(board_id);
    fs::create_dir_all(media_dir.join("thumb")).unwrap();
    fs::write(media_dir.join("gn1.png"), b"ORIGINAL-BYTES").unwrap();
    fs::write(media_dir.join("thumb").join("gn1.webp"), b"THUMB-BYTES").unwrap();

    let mut node = sample_node(board_id, "gn1", "带图节点");
    node.image_blob_key = Some(format!("{board_id}/gn1.png"));
    node.thumb_blob_key = Some(format!("{board_id}/thumb/gn1.webp"));
    {
        let conn = database.lock();
        db::upsert_node(&conn, &node).unwrap();
    }

    // 撤销要用的快照（形状 = restore_board 期待的 {nodes,edges,groups}）
    let snapshot = {
        let conn = database.lock();
        let data = db::get_board_data(&conn, board_id).unwrap();
        serde_json::json!({ "nodes": data.nodes, "edges": data.edges, "groups": data.groups })
    };

    // --- 删节点：库记录消失，媒体进回收站 ---
    let moved = {
        let conn = database.lock();
        gc::delete_nodes_with_gc(&conn, &dir, board_id, &["gn1".to_string()]).unwrap()
    };
    assert_eq!(moved, 2, "原图 + 缩略图都应移入回收站");
    assert!(!media_dir.join("gn1.png").exists(), "原图应离开 media");
    assert!(
        dir.join("trash").join(board_id).join("gn1.png").exists(),
        "原图应进回收站"
    );
    assert!(
        dir.join("trash")
            .join(board_id)
            .join("thumb")
            .join("gn1.webp")
            .exists(),
        "缩略图应进回收站"
    );
    {
        let conn = database.lock();
        assert!(db::get_node(&conn, board_id, "gn1").unwrap().is_none());
    }

    // --- 撤销：快照恢复，媒体从回收站搬回来，字节一致 ---
    let restored = {
        let conn = database.lock();
        gc::restore_board_with_gc(&conn, &dir, board_id, &snapshot).unwrap()
    };
    assert_eq!(restored, 2, "两个文件都该搬回");
    assert!(media_dir.join("gn1.png").exists(), "撤销后原图必须回来");
    assert_eq!(
        fs::read(media_dir.join("gn1.png")).unwrap(),
        b"ORIGINAL-BYTES",
        "回来的必须是同一份字节"
    );
    {
        let conn = database.lock();
        assert!(db::get_node(&conn, board_id, "gn1").unwrap().is_some());
    }
}

/// 共用媒体不能被误删：两个节点指向同一 blob，删一个，文件应原地不动。
#[test]
fn gc_keeps_blob_still_referenced_by_another_node() {
    use ranmiki_canvas_lib::gc;

    let dir = tmp_dir("gc-shared");
    let database = Db::open(&dir).unwrap();
    let board_id = "board-share";
    {
        let conn = database.lock();
        db::create_board(&conn, board_id, "共用测试", 1000).unwrap();
    }
    let media_dir = database.data_dir.join("media").join(board_id);
    fs::create_dir_all(&media_dir).unwrap();
    fs::write(media_dir.join("shared.png"), b"SHARED").unwrap();

    let mut a = sample_node(board_id, "a", "A");
    a.image_blob_key = Some(format!("{board_id}/shared.png"));
    a.thumb_blob_key = None;
    let mut b = sample_node(board_id, "b", "B");
    b.image_blob_key = Some(format!("{board_id}/shared.png"));
    b.thumb_blob_key = None;
    {
        let conn = database.lock();
        db::upsert_node(&conn, &a).unwrap();
        db::upsert_node(&conn, &b).unwrap();
    }

    let moved = {
        let conn = database.lock();
        gc::delete_nodes_with_gc(&conn, &dir, board_id, &["a".to_string()]).unwrap()
    };
    assert_eq!(moved, 0, "还有节点引用，不该回收");
    assert!(media_dir.join("shared.png").exists(), "文件必须原地保留");
}

/// 回收站过期清理：7 天前的文件会被删，新文件保留。
#[test]
fn trash_prune_removes_only_expired_files() {
    use ranmiki_canvas_lib::media;

    let dir = tmp_dir("trash-prune");
    let stale = dir.join("trash").join("b").join("old.png");
    let fresh = dir.join("trash").join("b").join("new.png");
    fs::create_dir_all(stale.parent().unwrap()).unwrap();
    fs::write(&stale, b"old").unwrap();
    fs::write(&fresh, b"new").unwrap();

    // 把 old.png 的 mtime 拨到 10 天前
    let old_time = std::time::SystemTime::now() - std::time::Duration::from_secs(10 * 24 * 3600);
    filetime_set(&stale, old_time);

    let removed = media::prune_trash(&dir, media::TRASH_KEEP_DAYS);
    assert_eq!(removed, 1, "只删过期的那一个");
    assert!(!stale.exists(), "10 天前的应被删");
    assert!(fresh.exists(), "新的必须保留");
}

/// Rust std 没有改 mtime 的 API。Windows 用 PowerShell，其它系统用 GNU touch。
fn filetime_set(path: &std::path::Path, time: std::time::SystemTime) {
    if cfg!(windows) {
        let _ = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                &format!(
                    "(Get-Item -LiteralPath '{}').LastWriteTime = (Get-Date).AddDays(-10)",
                    path.display()
                ),
            ])
            .output();
        return;
    }
    let secs = time
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let stamp = format!("@{secs}");
    let status = std::process::Command::new("touch")
        .args(["-d", &stamp, &path.display().to_string()])
        .status()
        .expect("touch 应存在");
    assert!(status.success(), "touch 没能把 mtime 拨到过去");
}

/// 缩略图生成：尺寸不超过 720，且能解码回来。
#[test]
fn thumbnail_is_capped_and_decodable() {
    // 造一张 1600x1200 的 PNG
    let img = image::RgbImage::from_fn(1600, 1200, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
    });
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();

    let thumb = ranmiki_canvas_lib::media::make_thumbnail(&png, 720).unwrap();
    let decoded = image::load_from_memory(&thumb).unwrap();
    assert!(decoded.width() <= 720 && decoded.height() <= 720);
    assert!(thumb.len() < png.len(), "缩略图应比原图小");
}

// --- P005 模板板导入 -------------------------------------------------------

const SHEET_FILES: &[&str] = &[
    "S1_half.png",
    "S2_full.png",
    "S3_turnaround.png",
    "S4_faces.png",
    "S5_winter.png",
    "S6_indoor.png",
    "S7_indoor_bust.png",
    "S8_gothic.png",
    "S9_gothic_kneel.png",
    "S10_detail_clothing.png",
    "S11_detail_accessories.png",
    "S12_detail_eyes.png",
];

const LABEL_BODY: &str = "\
S1 半身主图是唯一外形基准。\n\
S2 全身 · S3 三视图 · S4 表情 —— 参考 S1。\n\
S5–S9 服装差分 —— 参考 S1 的脸与 S2 的比例。\n\
S10–S12 局部拆解 —— 参考 S1 的发饰、服饰与眼部。";

fn png_bytes(w: u32, h: u32, color: [u8; 3]) -> Vec<u8> {
    let image = image::RgbImage::from_pixel(w, h, image::Rgb(color));
    let mut buf = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
        .unwrap();
    buf
}

fn write_zip(path: &Path, files: &[(String, Vec<u8>)]) {
    let file = fs::File::create(path).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, bytes) in files {
        zip.start_file(name, opts).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}

/// `sizes` 与 SHEET_FILES 一一对应。返回文件名 → 原始 PNG 字节，方便核对原图没被重编码。
fn build_sheet_zip(path: &Path, prefix: &str, sizes: &[(u32, u32)]) -> HashMap<String, Vec<u8>> {
    assert_eq!(sizes.len(), SHEET_FILES.len());
    let mut files = Vec::new();
    let mut by_name = HashMap::new();
    for (name, &(w, h)) in SHEET_FILES.iter().zip(sizes) {
        let bytes = png_bytes(w, h, [30, 60, 90]);
        by_name.insert((*name).to_string(), bytes.clone());
        files.push((format!("{prefix}{name}"), bytes));
    }
    files.push((
        "ranmiki-character-sheet-main/README.md".into(),
        b"# not an image".to_vec(),
    ));
    write_zip(path, &files);
    by_name
}

fn layout_sizes() -> Vec<(u32, u32)> {
    vec![
        (100, 100),
        (50, 100),
        (2000, 1000),
        (100, 100),
        (100, 100),
        (100, 100),
        (100, 100),
        (100, 100),
        (100, 100),
        (100, 100),
        (100, 100),
        (200, 40),
    ]
}

fn open_board(tag: &str) -> (PathBuf, Db, String) {
    let dir = tmp_dir(tag);
    let database = Db::open(&dir).unwrap();
    let id = format!("board-{tag}");
    {
        let conn = database.lock();
        db::create_board(&conn, &id, "测试板", 1).unwrap();
    }
    (dir, database, id)
}

fn node<'a>(data: &'a db::BoardData, id: &str) -> &'a CanvasNode {
    data.nodes
        .iter()
        .find(|node| node.id == id)
        .unwrap_or_else(|| panic!("缺少节点 {id}"))
}

fn group<'a>(data: &'a db::BoardData, title: &str) -> &'a CanvasGroup {
    data.groups
        .iter()
        .find(|group| group.title == title)
        .unwrap_or_else(|| panic!("缺少分组 {title}"))
}

/// GitHub「Download ZIP」那种多一层目录 + assets/ 的压缩包，导入后是 14 节点、5 组、12 条线。
#[test]
fn preset_import_builds_fourteen_nodes_five_groups_and_lineage() {
    let (dir, database, board) = open_board("preset-layout");
    let zip_path = dir.join("sheet.zip");
    let payloads = build_sheet_zip(
        &zip_path,
        "ranmiki-character-sheet-main/assets/",
        &layout_sizes(),
    );
    {
        let conn = database.lock();
        preset::import_character_sheet(&conn, &dir, &board, &zip_path).unwrap();
        let data = db::get_board_data(&conn, &board).unwrap();

        assert_eq!(data.nodes.len(), 14, "12 图 + 锁定清单 + 设定集文本");
        assert_eq!(data.edges.len(), 12, "11 条参考 + 1 条锁定");
        assert_eq!(data.groups.len(), 5);

        let s1 = node(&data, "preset-s1");
        assert_eq!(s1.title, "S1 半身主图 · 基准");
        assert_eq!(s1.status.as_deref(), Some("baseline"));
        assert_eq!(s1.preset_key.as_deref(), Some("s1"));
        assert_eq!(s1.natural_w, Some(100));
        assert_eq!(s1.natural_h, Some(100));
        assert_eq!(s1.w, 260.0);
        assert_eq!(s1.h, 294.0);
        assert_eq!(s1.x, 30.0);
        assert_eq!(s1.y, 570.0);
        assert_eq!(s1.orig_filename.as_deref(), Some("S1_half.png"));
        assert_eq!(s1.mime.as_deref(), Some("image/png"));
        assert!(!s1.locked);

        let s2 = node(&data, "preset-s2");
        assert_eq!(s2.status.as_deref(), Some("candidate"));
        assert_eq!(s2.natural_w, Some(50));
        assert_eq!(s2.natural_h, Some(100));
        assert_eq!(s2.h, 554.0, "高度跟原图比例走，不写死");
        assert_eq!(s2.x, 730.0);
        assert_eq!(s2.y, 48.0);

        let s3 = node(&data, "preset-s3");
        assert_eq!(s3.natural_w, Some(2000));
        assert_eq!(s3.natural_h, Some(1000));
        assert_eq!(s3.h, 164.0);
        assert_eq!(s3.x, 1026.0);
        assert_eq!(s3.y, 48.0);
        assert_eq!(node(&data, "preset-s4").x, 1322.0);

        let s12 = node(&data, "preset-s12");
        assert_eq!(s12.natural_w, Some(200));
        assert_eq!(s12.natural_h, Some(40));
        assert_eq!(s12.h, 86.0);
        assert!(s12.h < node(&data, "preset-s10").h);

        let label = node(&data, "preset-label");
        assert_eq!(label.kind, "text");
        assert_eq!(label.title, "S1–S12 设定集 · v1.3.1");
        assert_eq!(label.body, LABEL_BODY);
        assert!(label.preset_key.is_none());
        assert_eq!(label.x, 30.0);
        assert_eq!(label.y, 48.0);
        assert_eq!(label.w, 340.0);
        assert_eq!(label.h, 150.0);

        let checklist = node(&data, "preset-checklist");
        assert_eq!(checklist.title, "锁定清单 · 兰未晞");
        assert!(checklist.body.contains("☐ 银白渐变紫发"));
        assert!(checklist.body.contains("☐ 八芒星胸针"));
        assert!(checklist.body.contains("☐ 右腕星光手链"));
        assert!(checklist.body.contains("☐ 约7.5头身"));
        assert_eq!(checklist.body.lines().count(), 8);
        assert_eq!(checklist.x, 30.0);
        assert_eq!(checklist.y, 234.0);
        assert_eq!(checklist.w, 340.0);
        assert_eq!(checklist.h, 300.0);
        assert!(
            checklist.checklist.is_none(),
            "勾选状态是 P008，这里只放正文"
        );

        assert!(data.nodes.iter().all(|node| !node.title.contains("提示词")));

        let base = group(&data, "基准与锁定");
        assert_eq!(base.color, "#f2c572");
        assert_eq!(base.x, 0.0);
        assert_eq!(base.y, 0.0);
        assert_eq!(base.w, 400.0);
        assert_eq!(base.h, 894.0);
        assert_eq!(
            base.items,
            vec!["preset-label", "preset-checklist", "preset-s1"]
        );

        let core = group(&data, "核心设定 S2–S4");
        assert_eq!(core.color, "#9b8cf2");
        assert_eq!(core.x, 700.0);
        assert_eq!(core.y, 0.0);
        assert_eq!(core.w, 912.0);
        assert_eq!(core.h, 632.0);
        assert_eq!(core.items, vec!["preset-s2", "preset-s3", "preset-s4"]);

        let costume = group(&data, "服装差分 S5–S9");
        assert_eq!(costume.color, "#7fb3e8");
        assert_eq!(costume.x, 700.0);
        assert_eq!(costume.y, 722.0);
        assert_eq!(costume.w, 1504.0);
        assert_eq!(costume.h, 372.0);
        assert_eq!(node(&data, "preset-s5").x, 730.0);
        assert_eq!(node(&data, "preset-s5").y, 770.0);
        assert_eq!(node(&data, "preset-s9").x, 1914.0);
        assert_eq!(node(&data, "preset-s9").y, 770.0);

        let detail = group(&data, "局部拆解 S10–S12");
        assert_eq!(detail.color, "#8fd0a8");
        assert_eq!(detail.y, 1184.0);
        assert!(detail.y > costume.y);
        assert_eq!(node(&data, "preset-s12").x, 1322.0);
        assert_eq!(node(&data, "preset-s12").y, 1232.0);

        let results = group(&data, "生成结果");
        assert_eq!(results.color, "#e79ec4");
        assert_eq!(results.x, 2504.0);
        assert!(results.x > core.x);
        assert_eq!(results.w, 780.0);
        assert_eq!(results.h, 540.0);
        assert!(results.items.is_empty());
        assert!(data
            .nodes
            .iter()
            .all(|node| node.group_id.as_deref() != Some(&results.id)));

        let refs: Vec<&CanvasEdge> = data
            .edges
            .iter()
            .filter(|edge| edge.label == "参考")
            .collect();
        assert_eq!(refs.len(), 11);
        for key in [
            "s2", "s3", "s4", "s5", "s6", "s7", "s8", "s9", "s10", "s11", "s12",
        ] {
            assert!(
                refs.iter().any(
                    |edge| edge.from_id == "preset-s1" && edge.to_id == format!("preset-{key}")
                ),
                "S1 → {key} 应标「参考」"
            );
        }
        let lock = data.edges.iter().find(|edge| edge.label == "锁定").unwrap();
        assert_eq!(lock.from_id, "preset-checklist");
        assert_eq!(lock.to_id, "preset-s1");
    }

    let original = dir.join("media").join(&board).join("preset-s1.png");
    let thumb = dir
        .join("media")
        .join(&board)
        .join("thumb")
        .join("preset-s3.webp");
    assert_eq!(fs::read(&original).unwrap(), payloads["S1_half.png"]);
    let decoded = image::open(&thumb).unwrap();
    assert_eq!(decoded.width(), 720);
    assert_eq!(decoded.height(), 360);
    assert!(
        walk_files(&dir.join("media")).into_iter().all(|path| !path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .ends_with(".importing")),
        "成功后不应留下临时文件"
    );
}

/// 再导一次不叠节点。板上已有的节点/分组被换掉，消息和任务记录还在。
/// 坏压缩包在写库前失败，不会把已经导好的板清掉。
#[test]
fn preset_reimport_replaces_canvas_keeps_conversation_and_rejects_bad_zip() {
    let (dir, database, board) = open_board("preset-again");
    let zip_path = dir.join("sheet.zip");
    build_sheet_zip(&zip_path, "assets/", &layout_sizes());
    let user_blob = format!("{board}/user-extra.png");
    {
        let conn = database.lock();
        preset::import_character_sheet(&conn, &dir, &board, &zip_path).unwrap();

        let mut moved = sample_node(&board, "preset-s1", "S1 半身主图 · 基准");
        moved.x = 9999.0;
        db::upsert_node(&conn, &moved).unwrap();
        db::upsert_node(&conn, &sample_node(&board, "user-extra", "用户自己的图")).unwrap();
        db::upsert_group(
            &conn,
            &CanvasGroup {
                id: "user-group".into(),
                board_id: board.clone(),
                title: "我的组".into(),
                color: "#ffffff".into(),
                x: 1.0,
                y: 1.0,
                w: 10.0,
                h: 10.0,
                items: vec!["user-extra".into()],
            },
        )
        .unwrap();
        let media = dir.join("media").join(&board);
        fs::create_dir_all(&media).unwrap();
        fs::write(media.join("user-extra.png"), b"user-bytes").unwrap();
        db::upsert_message(
            &conn,
            &ChatMessage {
                id: "msg-1".into(),
                board_id: board.clone(),
                role: "user".into(),
                body: "别删我".into(),
                created_at: 1,
                ref_node_ids: vec![],
                result_node_ids: vec![],
                task_id: None,
            },
        )
        .unwrap();
        db::upsert_task(
            &conn,
            &GenTask {
                id: "task-1".into(),
                board_id: board.clone(),
                task_node_id: Some("user-extra".into()),
                status: "pending".into(),
                wake_state: "queued".into(),
                media_type: "image".into(),
                ratio: Some("1:1".into()),
                duration_tier: None,
                count: 1,
                ref_node_ids: vec![],
                result_node_ids: vec![],
                error: None,
                provider: Some("comfy".into()),
                external_task_id: None,
                external_kind: None,
                created_at: 1,
                updated_at: 1,
            },
        )
        .unwrap();

        preset::import_character_sheet(&conn, &dir, &board, &zip_path).unwrap();
        let data = db::get_board_data(&conn, &board).unwrap();
        assert_eq!(data.nodes.len(), 14);
        assert_eq!(data.edges.len(), 12);
        assert_eq!(data.groups.len(), 5);
        assert_eq!(node(&data, "preset-s1").x, 30.0, "再导入把模板节点摆回原位");
        assert!(data.nodes.iter().all(|node| node.id != "user-extra"));
        assert!(data.groups.iter().all(|group| group.id != "user-group"));
        let (messages, tasks) = db::get_conversation(&conn, &board).unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].body, "别删我");
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].id, "task-1");
    }
    let trashed = dir.join("trash").join(&user_blob);
    assert!(trashed.is_file(), "被换掉的用户媒体应进回收站");
    assert!(!dir.join("media").join(&user_blob).exists());

    let bad = dir.join("bad.zip");
    fs::write(&bad, b"this is not a zip").unwrap();
    let conn = database.lock();
    let err = preset::import_character_sheet(&conn, &dir, &board, &bad).unwrap_err();
    assert!(err.contains("不是有效 zip"), "{err}");
    let data = db::get_board_data(&conn, &board).unwrap();
    assert_eq!(data.nodes.len(), 14, "坏包不能清掉已经导好的板");
    assert_eq!(node(&data, "preset-s1").natural_w, Some(100));
}

#[test]
fn preset_import_rejects_bad_archives_without_writing() {
    let (dir, database, board) = open_board("preset-bad");
    let conn = database.lock();

    let missing_board =
        preset::import_character_sheet(&conn, &dir, "no-such-board", &dir.join("missing.zip"))
            .unwrap_err();
    assert!(missing_board.contains("不存在"), "{missing_board}");

    let not_zip = dir.join("not.zip");
    fs::write(&not_zip, b"hello").unwrap();
    let err = preset::import_character_sheet(&conn, &dir, &board, &not_zip).unwrap_err();
    assert!(err.contains("不是有效 zip"), "{err}");

    let mut sizes = layout_sizes();
    sizes[6] = (8, 8);
    let mut files = Vec::new();
    for (name, &(w, h)) in SHEET_FILES.iter().zip(&sizes) {
        if *name == "S7_indoor_bust.png" {
            continue;
        }
        files.push((name.to_string(), png_bytes(w, h, [1, 2, 3])));
    }
    let missing = dir.join("missing.zip");
    write_zip(&missing, &files);
    let err = preset::import_character_sheet(&conn, &dir, &board, &missing).unwrap_err();
    assert!(err.contains("S7_indoor_bust.png"), "{err}");

    let mut slipped = files.clone();
    slipped.push(("../escape.txt".into(), b"pwned".to_vec()));
    slipped.push(("S7_indoor_bust.png".into(), png_bytes(8, 8, [1, 2, 3])));
    let evil = dir.join("evil.zip");
    write_zip(&evil, &slipped);
    let err = preset::import_character_sheet(&conn, &dir, &board, &evil).unwrap_err();
    assert!(err.contains("非法路径"), "{err}");
    assert!(!dir.join("escape.txt").exists());
    assert!(!dir.parent().unwrap().join("escape.txt").exists());

    let mut garbage = Vec::new();
    for name in SHEET_FILES {
        let bytes = if *name == "S1_half.png" {
            b"not a png".to_vec()
        } else {
            png_bytes(8, 8, [4, 5, 6])
        };
        garbage.push(((*name).to_string(), bytes));
    }
    let garbage_zip = dir.join("garbage.zip");
    write_zip(&garbage_zip, &garbage);
    let err = preset::import_character_sheet(&conn, &dir, &board, &garbage_zip).unwrap_err();
    assert!(err.contains("S1_half.png"), "{err}");

    let mut jpeg_files = Vec::new();
    let jpeg = {
        let image = image::RgbImage::from_pixel(8, 8, image::Rgb([9, 9, 9]));
        let mut buf = Vec::new();
        image
            .write_to(
                &mut std::io::Cursor::new(&mut buf),
                image::ImageFormat::Jpeg,
            )
            .unwrap();
        buf
    };
    for name in SHEET_FILES {
        let bytes = if *name == "S1_half.png" {
            jpeg.clone()
        } else {
            png_bytes(8, 8, [4, 5, 6])
        };
        jpeg_files.push(((*name).to_string(), bytes));
    }
    let jpeg_zip = dir.join("jpeg.zip");
    write_zip(&jpeg_zip, &jpeg_files);
    let err = preset::import_character_sheet(&conn, &dir, &board, &jpeg_zip).unwrap_err();
    assert!(err.contains("必须是 PNG"), "{err}");

    let data = db::get_board_data(&conn, &board).unwrap();
    assert!(data.nodes.is_empty());
    assert!(data.edges.is_empty());
    assert!(data.groups.is_empty());
}

/// 同名文件同时出现在根目录、assets/ 和 __MACOSX 时，用 assets/ 里的那张。
/// 只有根目录时也能导入。文件名大小写不敏感。
#[test]
fn preset_import_prefers_assets_and_accepts_zip_root() {
    let (dir, database, board) = open_board("preset-rank");
    let zip_path = dir.join("ranked.zip");
    let mut files = Vec::new();
    for name in SHEET_FILES {
        let (root, assets, apple) = if *name == "S1_half.png" {
            ((10, 10), (80, 40), (4, 4))
        } else {
            ((16, 16), (16, 16), (16, 16))
        };
        files.push(((*name).to_string(), png_bytes(root.0, root.1, [1, 0, 0])));
        files.push((
            format!("assets/{name}"),
            png_bytes(assets.0, assets.1, [0, 1, 0]),
        ));
        files.push((
            format!("__MACOSX/assets/{name}"),
            png_bytes(apple.0, apple.1, [0, 0, 1]),
        ));
    }
    write_zip(&zip_path, &files);
    {
        let conn = database.lock();
        preset::import_character_sheet(&conn, &dir, &board, &zip_path).unwrap();
        let data = db::get_board_data(&conn, &board).unwrap();
        assert_eq!(node(&data, "preset-s1").natural_w, Some(80));
        assert_eq!(node(&data, "preset-s1").natural_h, Some(40));
        assert_eq!(data.nodes.len(), 14);
    }

    let root_zip = dir.join("root.zip");
    let mut root_files = Vec::new();
    for name in SHEET_FILES {
        let entry = if *name == "S1_half.png" {
            "S1_Half.PNG".to_string()
        } else {
            (*name).to_string()
        };
        root_files.push((entry, png_bytes(24, 24, [7, 7, 7])));
    }
    write_zip(&root_zip, &root_files);
    let conn = database.lock();
    preset::import_character_sheet(&conn, &dir, &board, &root_zip).unwrap();
    let data = db::get_board_data(&conn, &board).unwrap();
    assert_eq!(data.nodes.len(), 14, "根目录的 PNG 再导一次仍然是一套");
    assert_eq!(node(&data, "preset-s1").natural_w, Some(24));
    assert_eq!(
        node(&data, "preset-s1").orig_filename.as_deref(),
        Some("S1_half.png")
    );
}

/// 文件落位中途失败时，库行和媒体字节都与导入前一致。第一次导入和覆盖再导入都要退回去。
#[test]
fn preset_promote_failure_leaves_board_and_media_unchanged() {
    let (dir, database, board) = open_board("preset-rollback");
    let zip_path = dir.join("sheet.zip");
    build_sheet_zip(&zip_path, "assets/", &layout_sizes());

    {
        let conn = database.lock();
        let before_board = serde_json::to_value(db::get_board_data(&conn, &board).unwrap()).unwrap();
        let before_media = media_snapshot(&dir);
        let err = preset::import_character_sheet_fail_promote_after(
            &conn, &dir, &board, &zip_path, 3,
        )
        .unwrap_err();
        assert!(err.contains("文件落位失败"), "{err}");
        let after_board = serde_json::to_value(db::get_board_data(&conn, &board).unwrap()).unwrap();
        assert_eq!(before_board, after_board, "第一次导入失败不能写入节点");
        assert_eq!(media_snapshot(&dir), before_media, "第一次导入失败不能留下媒体");
        assert!(
            !dir_has_sidecar(&dir),
            "失败后不能留下 .importing 或 .preset-bak"
        );
    }

    {
        let conn = database.lock();
        preset::import_character_sheet(&conn, &dir, &board, &zip_path).unwrap();
        db::upsert_node(&conn, &sample_node(&board, "user-extra", "用户自己的图")).unwrap();
        let media = dir.join("media").join(&board);
        fs::create_dir_all(&media).unwrap();
        fs::write(media.join("user-extra.png"), b"keep-these-bytes").unwrap();
        db::upsert_message(
            &conn,
            &ChatMessage {
                id: "msg-keep".into(),
                board_id: board.clone(),
                role: "user".into(),
                body: "还在".into(),
                created_at: 7,
                ref_node_ids: vec![],
                result_node_ids: vec![],
                task_id: None,
            },
        )
        .unwrap();

        let before_board = serde_json::to_value(db::get_board_data(&conn, &board).unwrap()).unwrap();
        let before_talk = serde_json::to_value(db::get_conversation(&conn, &board).unwrap()).unwrap();
        let before_media = media_snapshot(&dir);
        assert!(before_media.iter().any(|(path, bytes)| {
            path.ends_with("user-extra.png") && bytes == b"keep-these-bytes"
        }));
        assert!(before_media.iter().any(|(path, _)| path.ends_with("preset-s1.png")));

        let err = preset::import_character_sheet_fail_promote_after(
            &conn, &dir, &board, &zip_path, 3,
        )
        .unwrap_err();
        assert!(err.contains("文件落位失败"), "{err}");
        let after_board = serde_json::to_value(db::get_board_data(&conn, &board).unwrap()).unwrap();
        let after_talk = serde_json::to_value(db::get_conversation(&conn, &board).unwrap()).unwrap();
        assert_eq!(before_board, after_board, "再导入失败要把节点原样留下");
        assert_eq!(before_talk, after_talk, "再导入失败不能动对话");
        assert_eq!(media_snapshot(&dir), before_media, "再导入失败要把原图字节原样留下");
        assert!(!dir_has_sidecar(&dir), "失败后不能留下 .importing 或 .preset-bak");
    }
}

fn media_snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files = walk_files(&dir.join("media"));
    files.extend(walk_files(&dir.join("trash")));
    files.sort();
    files
        .into_iter()
        .map(|path| {
            let rel = path
                .strip_prefix(dir)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            (rel, fs::read(&path).unwrap())
        })
        .collect()
}

fn dir_has_sidecar(dir: &Path) -> bool {
    walk_files(dir).into_iter().any(|path| {
        let name = path.file_name().unwrap().to_string_lossy();
        name.ends_with(".importing") || name.ends_with(".preset-bak")
    })
}

fn task_row(board_id: &str, id: &str) -> GenTask {
    GenTask {
        id: id.into(),
        board_id: board_id.into(),
        task_node_id: None,
        status: "pending".into(),
        wake_state: "queued".into(),
        media_type: "image".into(),
        ratio: Some("1:1".into()),
        duration_tier: None,
        count: 1,
        ref_node_ids: vec![],
        result_node_ids: vec![],
        error: None,
        provider: Some("comfy".into()),
        external_task_id: None,
        external_kind: None,
        created_at: 1,
        updated_at: 1,
    }
}

fn message_row(board_id: &str, id: &str, body: &str) -> ChatMessage {
    ChatMessage {
        id: id.into(),
        board_id: board_id.into(),
        role: "user".into(),
        body: body.into(),
        created_at: 1,
        ref_node_ids: vec![],
        result_node_ids: vec![],
        task_id: None,
    }
}

/// 两张板互不可见；删一张不碰到另一张；最后一张和空标题、不存在的板都被拦住。
#[test]
fn multi_board_isolation_delete_guards_and_empty_title() {
    let dir = tmp_dir("multi-board");
    let database = Db::open(&dir).unwrap();
    {
        let conn = database.lock();
        db::create_board(&conn, "b1", "第一张", 10).unwrap();
        db::create_board(&conn, "b2", "第二张", 20).unwrap();
        db::upsert_node(&conn, &sample_node("b1", "n1", "板上的图")).unwrap();
        db::upsert_node(&conn, &sample_node("b2", "n2", "另一张的图")).unwrap();
        db::upsert_message(&conn, &message_row("b1", "m1", "只在第一张")).unwrap();
        db::upsert_message(&conn, &message_row("b2", "m2", "只在第二张")).unwrap();
        db::upsert_task(&conn, &task_row("b1", "t1")).unwrap();
        db::upsert_task(&conn, &task_row("b2", "t2")).unwrap();

        let b1 = db::get_board_data(&conn, "b1").unwrap();
        let b2 = db::get_board_data(&conn, "b2").unwrap();
        assert_eq!(b1.nodes.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), vec!["n1"]);
        assert_eq!(b2.nodes.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), vec!["n2"]);
        let (m1, t1) = db::get_conversation(&conn, "b1").unwrap();
        let (m2, t2) = db::get_conversation(&conn, "b2").unwrap();
        assert_eq!(m1.len(), 1);
        assert_eq!(m1[0].body, "只在第一张");
        assert_eq!(t1.len(), 1);
        assert_eq!(t1[0].id, "t1");
        assert_eq!(m2[0].body, "只在第二张");
        assert_eq!(t2[0].id, "t2");

        let empty = db::create_board(&conn, "nope", "   ", 30).unwrap_err();
        assert!(empty.contains("不能为空"), "{empty}");
        let renamed = db::rename_board(&conn, "b2", " \n ", 40).unwrap_err();
        assert!(renamed.contains("不能为空"), "{renamed}");
        let boards = db::list_boards(&conn).unwrap();
        assert_eq!(boards.iter().find(|b| b.id == "b2").unwrap().title, "第二张");
    }

    let b1_media = dir.join("media").join("b1").join("n1.png");
    let b2_media = dir.join("media").join("b2").join("n2.png");
    let ghost_media = dir.join("media").join("ghost").join("x.png");
    fs::create_dir_all(b1_media.parent().unwrap()).unwrap();
    fs::create_dir_all(b2_media.parent().unwrap()).unwrap();
    fs::create_dir_all(ghost_media.parent().unwrap()).unwrap();
    fs::write(&b1_media, b"board-1").unwrap();
    fs::write(&b2_media, b"board-2").unwrap();
    fs::write(&ghost_media, b"leave-me").unwrap();

    ranmiki_canvas_lib::remove_board(&database, "b1").unwrap();
    assert!(!dir.join("media").join("b1").exists(), "删掉的板媒体目录应消失");
    assert_eq!(fs::read(&b2_media).unwrap(), b"board-2");
    {
        let conn = database.lock();
        assert!(db::get_board_data(&conn, "b1").is_err() || db::get_board_data(&conn, "b1").unwrap().nodes.is_empty());
        let b2 = db::get_board_data(&conn, "b2").unwrap();
        assert_eq!(b2.nodes.len(), 1);
        assert_eq!(b2.nodes[0].title, "另一张的图");
        let (messages, tasks) = db::get_conversation(&conn, "b2").unwrap();
        assert_eq!(messages.len(), 1);
        assert!(tasks.iter().any(|t| t.id == "t2"));
        let (gone_m, gone_t) = db::get_conversation(&conn, "b1").unwrap();
        assert!(gone_m.is_empty() && gone_t.is_empty());
        for table in ["nodes", "edges", "groups", "tasks", "messages"] {
            let n: i64 = conn
                .query_row(
                    &format!("SELECT COUNT(*) FROM {table} WHERE board_id='b1'"),
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 0, "{table} 里不应残留 b1");
        }
    }

    let missing = ranmiki_canvas_lib::remove_board(&database, "ghost").unwrap_err();
    assert!(missing.contains("不存在"), "{missing}");
    assert_eq!(fs::read(&ghost_media).unwrap(), b"leave-me", "删不存在的板不能动媒体");

    let last = ranmiki_canvas_lib::remove_board(&database, "b2").unwrap_err();
    assert!(last.contains("至少保留一张画布"), "{last}");
    assert_eq!(fs::read(&b2_media).unwrap(), b"board-2", "拒绝删最后一张时媒体还在");
    let conn = database.lock();
    assert_eq!(db::list_boards(&conn).unwrap().len(), 1);
    assert_eq!(db::get_board_data(&conn, "b2").unwrap().nodes.len(), 1);
}

/// 同一套设定集先后导入两块板：每块都是 14/12/5，A 的行不动。
/// 再导入仍是 14。删掉 A 不带走 B 的媒体。
#[test]
fn preset_import_on_two_boards_keeps_each_copy() {
    let dir = tmp_dir("preset-two");
    let database = Db::open(&dir).unwrap();
    let zip_path = dir.join("sheet.zip");
    build_sheet_zip(&zip_path, "assets/", &layout_sizes());
    let b_png = {
        let conn = database.lock();
        db::create_board(&conn, "board-a", "A", 1).unwrap();
        db::create_board(&conn, "board-b", "B", 2).unwrap();
        preset::import_character_sheet(&conn, &dir, "board-a", &zip_path).unwrap();
        let a_before = serde_json::to_value(db::get_board_data(&conn, "board-a").unwrap()).unwrap();
        let a_data = db::get_board_data(&conn, "board-a").unwrap();
        assert_eq!(a_data.nodes.len(), 14);
        assert_eq!(a_data.edges.len(), 12);
        assert_eq!(a_data.groups.len(), 5);
        assert!(a_data.nodes.iter().any(|node| node.id == "preset-s1"));

        preset::import_character_sheet(&conn, &dir, "board-b", &zip_path).unwrap();
        let a_after = serde_json::to_value(db::get_board_data(&conn, "board-a").unwrap()).unwrap();
        assert_eq!(a_before, a_after, "导入 B 不能改 A 的节点、连线、分组");

        let b = db::get_board_data(&conn, "board-b").unwrap();
        assert_eq!(b.nodes.len(), 14);
        assert_eq!(b.edges.len(), 12);
        assert_eq!(b.groups.len(), 5);
        let a_s1 = a_data
            .nodes
            .iter()
            .find(|node| node.preset_key.as_deref() == Some("s1"))
            .unwrap();
        let b_s1 = b
            .nodes
            .iter()
            .find(|node| node.preset_key.as_deref() == Some("s1"))
            .unwrap();
        assert_eq!(a_s1.id, "preset-s1");
        assert_eq!(a_s1.board_id, "board-a");
        assert_ne!(b_s1.id, a_s1.id);
        assert_eq!(b_s1.board_id, "board-b");
        assert!(b_s1.image_blob_key.as_deref().unwrap().starts_with("board-b/"));

        preset::import_character_sheet(&conn, &dir, "board-a", &zip_path).unwrap();
        preset::import_character_sheet(&conn, &dir, "board-b", &zip_path).unwrap();
        let a_again = db::get_board_data(&conn, "board-a").unwrap();
        let b_again = db::get_board_data(&conn, "board-b").unwrap();
        assert_eq!(
            (a_again.nodes.len(), a_again.edges.len(), a_again.groups.len()),
            (14, 12, 5)
        );
        assert_eq!(
            (b_again.nodes.len(), b_again.edges.len(), b_again.groups.len()),
            (14, 12, 5)
        );
        assert!(a_again.nodes.iter().any(|node| node.id == "preset-s1"));
        assert!(b_again.nodes.iter().any(|node| node.id == b_s1.id));

        let key = b_s1.image_blob_key.clone().unwrap();
        let rel = key.trim_start_matches("board-b/");
        dir.join("media").join("board-b").join(rel)
    };
    let b_bytes = fs::read(&b_png).unwrap();
    assert!(!b_bytes.is_empty());
    ranmiki_canvas_lib::remove_board(&database, "board-a").unwrap();
    assert!(!dir.join("media").join("board-a").exists());
    assert_eq!(fs::read(&b_png).unwrap(), b_bytes, "删 A 不能动 B 的原图");
    let conn = database.lock();
    let b = db::get_board_data(&conn, "board-b").unwrap();
    assert_eq!(b.nodes.len(), 14);
    assert_eq!(b.edges.len(), 12);
    assert_eq!(b.groups.len(), 5);
}

fn walk_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(root) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(walk_files(&path));
        } else {
            out.push(path);
        }
    }
    out
}

fn read_http(sock: &mut std::net::TcpStream) -> String {
    use std::io::Read;
    sock.set_read_timeout(Some(std::time::Duration::from_secs(2)))
        .unwrap();
    let mut buf = Vec::new();
    let mut tmp = [0u8; 2048];
    loop {
        match sock.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    let header_end = buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
                    let header = String::from_utf8_lossy(&buf[..header_end]);
                    let length = header
                        .lines()
                        .find_map(|line| {
                            let rest = line.strip_prefix("Content-Length:")?;
                            rest.trim().parse::<usize>().ok()
                        })
                        .unwrap_or(0);
                    if buf.len() >= header_end + length {
                        break;
                    }
                }
            }
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

/// 本地假 DeepSeek。hold 用来测超时。返回 base URL 和收到的请求原文。
fn spawn_deepseek(status: u16, body: &str, hold: std::time::Duration) -> (String, std::sync::Arc<std::sync::Mutex<String>>) {
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(String::new()));
    let seen_bg = seen.clone();
    let body = body.to_string();
    std::thread::spawn(move || {
        let Ok((mut sock, _)) = listener.accept() else { return };
        let req = read_http(&mut sock);
        *seen_bg.lock().unwrap() = req;
        std::thread::sleep(hold);
        let resp = format!(
            "HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = sock.write_all(resp.as_bytes());
    });
    (format!("http://127.0.0.1:{port}"), seen)
}

fn chat_config(base: &str, timeout_ms: u64) -> ranmiki_canvas_lib::chat::ChatConfig {
    ranmiki_canvas_lib::chat::ChatConfig {
        base_url: base.into(),
        model: "deepseek-chat".into(),
        timeout: std::time::Duration::from_millis(timeout_ms),
    }
}

#[test]
fn deepseek_key_is_sealed_and_roundtrips() {
    let dir = tmp_dir("seal-key");
    let key = "sk-test-fixture-not-a-real-key";
    ranmiki_canvas_lib::secrets::seal(&dir, key).unwrap();
    let stored = fs::read(dir.join("secrets").join("deepseek.bin")).unwrap();
    assert!(
        !stored.windows(key.len()).any(|window| window == key.as_bytes()),
        "密文文件里不能出现明文密钥"
    );
    assert_eq!(ranmiki_canvas_lib::secrets::open(&dir).unwrap().as_deref(), Some(key));
}

#[test]
fn deepseek_chat_replies_on_the_requesting_board_only() {
    let dir = tmp_dir("deepseek-ok");
    let database = Db::open(&dir).unwrap();
    ranmiki_canvas_lib::secrets::seal(&database.data_dir, "sk-test-fixture").unwrap();
    {
        let conn = database.lock();
        db::create_board(&conn, "board-a", "A", 1).unwrap();
        db::create_board(&conn, "board-b", "B", 2).unwrap();
        let mut foreign = sample_node("board-b", "secret-node", "只属于B的标题");
        foreign.body = "B的正文不该进A的请求".into();
        db::upsert_node(&conn, &foreign).unwrap();
    }
    let reply = r#"{"choices":[{"message":{"role":"assistant","content":"下一张画雪地里的她"}}]}"#;
    let (base, seen) = spawn_deepseek(200, reply, std::time::Duration::from_millis(0));
    let result = ranmiki_canvas_lib::chat::send_chat(
        &database,
        "board-a",
        "下一张画什么",
        &["secret-node".into()],
        &chat_config(&base, 2000),
    )
    .unwrap();
    assert_eq!(result["replied"], true);
    assert_eq!(result["wakeState"], "queued");
    assert!(result["taskNodeId"].is_null());
    let conn = database.lock();
    let (a_messages, a_tasks) = db::get_conversation(&conn, "board-a").unwrap();
    let (b_messages, _) = db::get_conversation(&conn, "board-b").unwrap();
    assert!(a_tasks.is_empty(), "对话模式不建生图任务");
    assert_eq!(a_messages.len(), 2);
    assert_eq!(a_messages[0].role, "user");
    assert_eq!(a_messages[0].body, "下一张画什么");
    assert_eq!(a_messages[1].role, "assistant");
    assert_eq!(a_messages[1].body, "下一张画雪地里的她");
    assert!(b_messages.is_empty());
    let request = seen.lock().unwrap().clone();
    assert!(request.contains("Bearer sk-test-fixture"));
    assert!(request.contains("\"stream\":false"));
    assert!(!request.contains("只属于B的标题"), "别的板的节点不能进提示");
}

#[test]
fn deepseek_failure_writes_nothing_and_timeout_settles() {
    let dir = tmp_dir("deepseek-fail");
    let database = Db::open(&dir).unwrap();
    {
        let conn = database.lock();
        db::create_board(&conn, "board-a", "A", 1).unwrap();
    }
    let missing = ranmiki_canvas_lib::chat::send_chat(
        &database,
        "board-a",
        "你好",
        &[],
        &chat_config("http://127.0.0.1:9", 300),
    )
    .unwrap_err();
    assert!(missing.contains("还没有配置"), "{missing}");

    ranmiki_canvas_lib::secrets::seal(&database.data_dir, "sk-test-fixture").unwrap();
    let (base, _) = spawn_deepseek(500, "nope sk-test-fixture", std::time::Duration::from_millis(0));
    let err = ranmiki_canvas_lib::chat::send_chat(
        &database,
        "board-a",
        "你好",
        &[],
        &chat_config(&base, 2000),
    )
    .unwrap_err();
    assert!(err.contains("500"), "{err}");
    assert!(!err.contains("sk-test-fixture"), "错误里不能带密钥");
    let conn = database.lock();
    let (messages, _) = db::get_conversation(&conn, "board-a").unwrap();
    drop(conn);
    assert!(messages.is_empty(), "失败不落半截对话");

    let (slow, _) = spawn_deepseek(
        200,
        r#"{"choices":[{"message":{"content":"太慢"}}]}"#,
        std::time::Duration::from_secs(3),
    );
    let timed = ranmiki_canvas_lib::chat::send_chat(
        &database,
        "board-a",
        "还在吗",
        &[],
        &chat_config(&slow, 200),
    )
    .unwrap_err();
    assert!(timed.contains("超时") || timed.contains("失败"), "{timed}");
    let conn = database.lock();
    let (messages, _) = db::get_conversation(&conn, "board-a").unwrap();
    assert!(messages.is_empty());
}

#[test]
fn image_mode_does_not_call_deepseek() {
    let dir = tmp_dir("deepseek-image");
    let database = Db::open(&dir).unwrap();
    ranmiki_canvas_lib::secrets::seal(&database.data_dir, "sk-test-fixture").unwrap();
    {
        let conn = database.lock();
        db::create_board(&conn, "board-a", "A", 1).unwrap();
    }
    let (_base, seen) = spawn_deepseek(200, r#"{"choices":[{"message":{"content":"不该出现"}}]}"#, std::time::Duration::from_millis(0));
    let result = ranmiki_canvas_lib::enqueue_media_message(
        &database,
        "board-a",
        "画一张",
        &[],
        "image",
        "1:1",
        1,
        "medium",
        None,
        None,
        None,
        None,
    )
    .unwrap();
    assert_eq!(result["wakeState"], "queued");
    assert!(result["taskNodeId"].is_string());
    assert!(seen.lock().unwrap().is_empty(), "图片模式不能打到 DeepSeek");
    let conn = database.lock();
    let (_, tasks) = db::get_conversation(&conn, "board-a").unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].status, "pending");
    assert_eq!(tasks[0].wake_state, "queued");
    assert_eq!(tasks[0].provider.as_deref(), Some("comfy"), "不传通道时默认本机 ComfyUI");
}

// --- P012b：资产库 ---------------------------------------------------------

/// 造一张真 PNG（image crate 能解码），资产测试要用真字节生成缩略图。
fn sample_png_pixels(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbImage::from_fn(w, h, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
    });
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    png
}

/// 资产 CRUD：导入落 _assets/、标题/标签改得动、删除进回收站。
#[test]
fn assets_migration_and_crud_roundtrip() {
    use ranmiki_canvas_lib::assets;

    let dir = tmp_dir("assets-crud");
    let database = Db::open(&dir).unwrap();
    let media_dir = database.data_dir.join("media");
    let png = sample_png_pixels(64, 48);

    let asset = {
        let conn = database.lock();
        assets::insert(
            &conn,
            &database.data_dir,
            "测试资产".into(),
            "test.png",
            "image/png".into(),
            &png,
            Some(64),
            Some(48),
        )
        .unwrap()
    };

    assert!(
        asset.blob_key.starts_with("_assets/"),
        "资产文件必须在 _assets/ 下: {}",
        asset.blob_key
    );
    assert!(media_dir.join(&asset.blob_key).exists(), "原图没落盘");
    let thumb_key = asset.thumb_key.clone().expect("缩略图应该生成");
    assert!(media_dir.join(&thumb_key).exists(), "缩略图没落盘");
    assert_eq!(asset.title, "测试资产");
    assert!(asset.tags.is_empty());
    assert_eq!(asset.natural_w, Some(64));

    // 列表读得回来
    {
        let conn = database.lock();
        let list = assets::list(&conn).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, asset.id);
        assert_eq!(list[0].blob_key, asset.blob_key);
    }

    // 改名 + 标签（空白标签要被过滤掉）
    {
        let conn = database.lock();
        assets::rename(&conn, &asset.id, "改名后").unwrap();
        assets::set_tags(
            &conn,
            &asset.id,
            &["白发".to_string(), "   ".to_string(), "礼服".to_string()],
        )
        .unwrap();
        let got = assets::get(&conn, &asset.id).unwrap().unwrap();
        assert_eq!(got.title, "改名后");
        assert_eq!(
            got.tags,
            vec!["白发".to_string(), "礼服".to_string()],
            "空白标签要过滤掉"
        );
    }

    // 空标题要拒绝，不能写进库
    {
        let conn = database.lock();
        assert!(assets::rename(&conn, &asset.id, "   ").is_err(), "空标题应报错");
    }

    // 删除：表行清掉，文件进回收站（不是直接销毁）
    {
        let conn = database.lock();
        assets::delete(&conn, &database.data_dir, &asset.id).unwrap();
        assert!(assets::list(&conn).unwrap().is_empty(), "表行应该删掉");
    }
    assert!(!media_dir.join(&asset.blob_key).exists(), "原图应已移出 media");
    assert!(
        database.data_dir.join("trash").join(&asset.blob_key).exists(),
        "原图应该在回收站里"
    );
}

/// 技术卡第十节第 3 条：画布回收的判据只看 nodes 表，资产的 blob 不能被误删。
#[test]
fn asset_blobs_are_never_collected_by_board_gc() {
    use ranmiki_canvas_lib::{assets, gc, media};

    let dir = tmp_dir("assets-gc");
    let database = Db::open(&dir).unwrap();
    let board_id = "board-assets";
    {
        let conn = database.lock();
        db::create_board(&conn, board_id, "资产板", 1).unwrap();
    }

    let png = sample_png_pixels(32, 32);
    let asset = {
        let conn = database.lock();
        assets::insert(
            &conn,
            &database.data_dir,
            "资产".into(),
            "a.png",
            "image/png".into(),
            &png,
            Some(32),
            Some(32),
        )
        .unwrap()
    };

    // 板上节点有自己的文件（sample_node 的 blob_key 规则是 <boardId>/<id>.png）
    {
        let conn = database.lock();
        db::upsert_node(&conn, &sample_node(board_id, "n1", "节点")).unwrap();
    }
    media::save_original(&database.data_dir, board_id, "n1", "png", &png).unwrap();

    // 候选 blob 里只有节点自己的，没有资产
    {
        let conn = database.lock();
        let keys = db::collect_blob_keys(&conn, board_id, &["n1".to_string()]).unwrap();
        assert!(
            keys.iter().all(|k| !k.starts_with("_assets/")),
            "资产的 blob 不能被当成画布节点的媒体: {keys:?}"
        );
        assert!(
            keys.contains(&format!("{board_id}/n1.png")),
            "节点自己的 blob 要收进来"
        );
    }

    // 删节点 + GC：只回收节点那份，资产文件原地不动
    {
        let conn = database.lock();
        gc::delete_nodes_with_gc(&conn, &database.data_dir, board_id, &["n1".to_string()])
            .unwrap();
    }
    let media_dir = database.data_dir.join("media");
    assert!(
        !media_dir.join(board_id).join("n1.png").exists(),
        "节点文件该进回收站"
    );
    assert!(
        media_dir.join(&asset.blob_key).exists(),
        "资产文件必须还在，不能被画布回收带走"
    );
}

/// 拖到画布是**复制**：节点拿到自己的一份，之后删资产不影响它。
#[test]
fn asset_copied_to_board_survives_asset_delete() {
    use ranmiki_canvas_lib::assets;

    let dir = tmp_dir("assets-copy");
    let database = Db::open(&dir).unwrap();
    let board_id = "board-copy";
    {
        let conn = database.lock();
        db::create_board(&conn, board_id, "复制板", 1).unwrap();
    }
    let png = sample_png_pixels(40, 60);
    let asset = {
        let conn = database.lock();
        assets::insert(
            &conn,
            &database.data_dir,
            "原资产".into(),
            "a.png",
            "image/png".into(),
            &png,
            Some(40),
            Some(60),
        )
        .unwrap()
    };

    let node_id = {
        let conn = database.lock();
        assets::add_to_board(
            &conn,
            &database.data_dir,
            board_id,
            &asset.id,
            100.0,
            200.0,
            300.0,
            334.0,
            &[],
        )
        .unwrap()
    };

    let (node_blob, node_thumb, node_title, node_w, node_natural, node_kind, node_x) = {
        let conn = database.lock();
        let data = db::get_board_data(&conn, board_id).unwrap();
        let n = data
            .nodes
            .iter()
            .find(|n| n.id == node_id)
            .expect("节点该建出来");
        (
            n.image_blob_key.clone().expect("节点要有原图"),
            n.thumb_blob_key.clone(),
            n.title.clone(),
            n.w,
            n.natural_w,
            n.kind.clone(),
            n.x,
        )
    };
    assert!(
        node_blob.starts_with(&format!("{board_id}/")),
        "复制到板目录，不是复用资产路径: {node_blob}"
    );
    assert_ne!(node_blob, asset.blob_key, "不能复用资产的 blob_key");
    assert_eq!(node_kind, "image");
    assert_eq!(node_title, "原资产");
    assert_eq!(node_w, 300.0);
    assert_eq!(node_x, 100.0);
    assert_eq!(node_natural, Some(40));
    assert!(node_thumb.is_some(), "缩略图该复制一份");

    let media_dir = database.data_dir.join("media");
    assert!(media_dir.join(&node_blob).exists(), "复制来的原图要落盘");

    // 删掉资产：节点这份必须还在
    {
        let conn = database.lock();
        assets::delete(&conn, &database.data_dir, &asset.id).unwrap();
    }
    assert!(
        media_dir.join(&node_blob).exists(),
        "删资产不该影响已复制到画布的节点"
    );
    assert!(
        !media_dir.join(&asset.blob_key).exists(),
        "资产自己的文件已移走"
    );
}

// --- P012c：卡片加号生成 ---------------------------------------------------

/// 卡片加号发起：任务节点落发起卡片右侧 +80，连线标签「生成自」。
#[test]
fn anchored_task_lands_right_of_card_with_generated_edge() {
    let dir = tmp_dir("anchored-task");
    let database = Db::open(&dir).unwrap();
    let board_id = "board-anchor";
    {
        let conn = database.lock();
        db::create_board(&conn, board_id, "锚点板", 1).unwrap();
        db::upsert_node(&conn, &sample_node(board_id, "src", "上游卡片")).unwrap();
    }

    let enqueued = ranmiki_canvas_lib::enqueue_media_message(
        &database,
        board_id,
        "用这张生成",
        &["src".to_string()],
        "image",
        "1:1",
        1,
        "medium",
        None,
        Some("src"),
        None,
        None,
    )
    .unwrap();
    let task_node_id = enqueued["taskNodeId"].as_str().unwrap().to_string();

    let conn = database.lock();
    let data = db::get_board_data(&conn, board_id).unwrap();
    let src = data.nodes.iter().find(|n| n.id == "src").unwrap();
    let task_node = data
        .nodes
        .iter()
        .find(|n| n.id == task_node_id)
        .expect("任务节点该建出来");
    assert_eq!(
        task_node.x,
        src.x + src.w + 80.0,
        "任务节点该落在发起卡片右侧 +80"
    );
    assert_eq!(task_node.y, src.y, "纵向对齐发起卡片");
    assert_eq!(task_node.kind, "task");

    let edge = data
        .edges
        .iter()
        .find(|e| e.to_id == task_node_id)
        .expect("上游到任务节点要有连线");
    assert_eq!(edge.label, "生成自", "卡片加号建的下游连线标签");
    assert_eq!(edge.from_id, "src");
}

/// 对照：对话抽屉发起（无锚点）保持老行为 —— 任务节点在原点、标签「参考」。
#[test]
fn chat_style_task_stays_at_origin_with_reference_edge() {
    let dir = tmp_dir("unanchored-task");
    let database = Db::open(&dir).unwrap();
    let board_id = "board-plain";
    {
        let conn = database.lock();
        db::create_board(&conn, board_id, "普通板", 1).unwrap();
        db::upsert_node(&conn, &sample_node(board_id, "ref", "参考图")).unwrap();
    }

    let enqueued = ranmiki_canvas_lib::enqueue_media_message(
        &database,
        board_id,
        "画一张",
        &["ref".to_string()],
        "image",
        "1:1",
        1,
        "medium",
        None,
        None,
        None,
        None,
    )
    .unwrap();
    let task_node_id = enqueued["taskNodeId"].as_str().unwrap().to_string();

    let conn = database.lock();
    let data = db::get_board_data(&conn, board_id).unwrap();
    let task_node = data
        .nodes
        .iter()
        .find(|n| n.id == task_node_id)
        .expect("任务节点该建出来");
    assert_eq!(
        (task_node.x, task_node.y),
        (0.0, 0.0),
        "无锚点时维持原行为（原点）"
    );
    let edge = data
        .edges
        .iter()
        .find(|e| e.to_id == task_node_id)
        .expect("参考连线要在");
    assert_eq!(edge.label, "参考");
}

// --- P016B P0-3：从节点手柄拖到空白处生成 ----------------------------------

/// 拖到空白处松手：任务节点以松手点为中心落位（图片任务卡 280×200），
/// 连线标签仍按锚点算「生成自」—— 位置用松手点，不退回「右侧 +80」。
#[test]
fn dragged_task_lands_centered_on_release_point() {
    let dir = tmp_dir("dropped-task");
    let database = Db::open(&dir).unwrap();
    let board_id = "board-drop";
    {
        let conn = database.lock();
        db::create_board(&conn, board_id, "松手板", 1).unwrap();
        db::upsert_node(&conn, &sample_node(board_id, "src", "上游卡片")).unwrap();
    }

    let enqueued = ranmiki_canvas_lib::enqueue_media_message(
        &database,
        board_id,
        "顺着这张画",
        &["src".to_string()],
        "image",
        "1:1",
        1,
        "medium",
        None,
        Some("src"),
        Some(500.0),
        Some(300.0),
    )
    .unwrap();
    let task_node_id = enqueued["taskNodeId"].as_str().unwrap().to_string();

    let conn = database.lock();
    let data = db::get_board_data(&conn, board_id).unwrap();
    let task_node = data
        .nodes
        .iter()
        .find(|n| n.id == task_node_id)
        .expect("任务节点该建出来");
    assert_eq!(
        (task_node.x, task_node.y),
        (500.0 - 280.0 / 2.0, 300.0 - 200.0 / 2.0),
        "任务节点该以松手点为中心"
    );
    let edge = data
        .edges
        .iter()
        .find(|e| e.to_id == task_node_id)
        .expect("上游到任务节点要有连线");
    assert_eq!(edge.label, "生成自", "从卡片拖出来的下游连线标签");
}

// --- P016B P1-8：组模板 -----------------------------------------------------

/// 存模板 → 换块板铺出来：节点、连线、分组都重建，图片不跟着复制（空壳等用户填）。
#[test]
fn template_saves_group_skeleton_and_applies_to_board() {
    let dir = tmp_dir("template");
    let database = Db::open(&dir).unwrap();
    let board_id = "board-tpl";
    let group_id = "grp-1";
    {
        let conn = database.lock();
        db::create_board(&conn, board_id, "模板板", 1).unwrap();
        let mut a = sample_node(board_id, "img-a", "参考图A");
        a.group_id = Some(group_id.into());
        let mut b = sample_node(board_id, "img-b", "参考图B");
        b.group_id = Some(group_id.into());
        b.x = 300.0;
        db::upsert_node(&conn, &a).unwrap();
        db::upsert_node(&conn, &b).unwrap();
        db::create_edge(&conn, board_id, "img-a", "img-b", "参考").unwrap();
        let group = CanvasGroup {
            id: group_id.into(),
            board_id: board_id.into(),
            title: "换装链路".into(),
            color: "#9b8cf2".into(),
            x: 0.0,
            y: 0.0,
            w: 600.0,
            h: 400.0,
            items: vec!["img-a".into(), "img-b".into()],
        };
        db::upsert_group(&conn, &group).unwrap();
    }

    let template = ranmiki_canvas_lib::templates::create(
        &database.lock(),
        &dir,
        board_id,
        group_id,
        "换装模板".into(),
        vec!["角色".into(), "   ".into(), "换装".into()],
        "先定脸再换衣服".into(),
    )
    .unwrap();
    assert_eq!(template.title, "换装模板");
    assert_eq!(
        template.tags,
        vec!["角色".to_string(), "换装".to_string()],
        "空标签该被清掉"
    );
    assert_eq!(template.node_count, 2);
    assert_eq!(template.payload["edges"][0]["label"], "参考", "组内连线要存进模板");
    assert_eq!(
        template.payload["nodes"][0]["x"].as_f64(),
        Some(10.5),
        "坐标该是相对组左上角的"
    );

    // 铺到同一块板的 (1000, 500)
    let created = ranmiki_canvas_lib::templates::apply(
        &database.lock(),
        board_id,
        &template.id,
        1000.0,
        500.0,
    )
    .unwrap();
    assert_eq!(created.len(), 2);
    {
        let conn = database.lock();
        let data = db::get_board_data(&conn, board_id).unwrap();
        let added = data
            .nodes
            .iter()
            .find(|n| n.id == created[0])
            .expect("模板节点该建出来");
        assert_eq!(
            (added.x, added.y),
            (1010.5, 520.25),
            "相对坐标平移到落点"
        );
        assert!(added.group_id.is_some(), "铺出来还是一个组");
        assert!(added.image_blob_key.is_none(), "模板不复制图片，图片节点是空壳");
        assert!(
            data.edges
                .iter()
                .any(|e| e.from_id == created[0] && e.to_id == created[1]),
            "组内连线要重建"
        );
        assert!(
            data.groups.iter().any(|g| g.id == added.group_id.clone().unwrap()),
            "包住成员的分组框要建出来"
        );
    }

    ranmiki_canvas_lib::templates::delete(&database.lock(), &dir, &template.id).unwrap();
    assert!(
        ranmiki_canvas_lib::templates::list_of(&database)
            .unwrap()
            .is_empty()
    );
}

// --- P016B P2：资产分类 -----------------------------------------------------

/// 分类只认预置值，空串表示未分类。
#[test]
fn asset_category_accepts_only_known_values() {
    use ranmiki_canvas_lib::assets;

    let dir = tmp_dir("asset-category");
    let database = Db::open(&dir).unwrap();
    let png = sample_png_pixels(16, 16);
    let asset = {
        let conn = database.lock();
        assets::insert(
            &conn,
            &database.data_dir,
            "分类测试".into(),
            "c.png",
            "image/png".into(),
            &png,
            Some(16),
            Some(16),
        )
        .unwrap()
    };
    assert_eq!(asset.category, "", "默认是未分类");

    {
        let conn = database.lock();
        assets::set_category(&conn, &asset.id, "角色").unwrap();
        assert!(
            assets::set_category(&conn, &asset.id, "乱写的").is_err(),
            "只认预置分类"
        );
        assert_eq!(
            assets::get(&conn, &asset.id).unwrap().unwrap().category,
            "角色"
        );
        assets::set_category(&conn, &asset.id, "").unwrap();
        assert_eq!(
            assets::get(&conn, &asset.id).unwrap().unwrap().category,
            "",
            "空串能清回未分类"
        );
    }
}

// --- P017：草稿生成节点 -----------------------------------------------------

/// 草稿节点只落节点和连线（不建任务）；写词开跑时，连过来的上游就是参考图，
/// 顺序按连线先后（和「图1/图2」对齐）；同一个节点不能重复起任务。
#[test]
fn task_draft_takes_incoming_edges_as_reference_order() {
    let dir = tmp_dir("task-draft");
    let database = Db::open(&dir).unwrap();
    let board_id = "board-draft";
    {
        let conn = database.lock();
        db::create_board(&conn, board_id, "草稿板", 1).unwrap();
        db::upsert_node(&conn, &sample_node(board_id, "a", "参考A")).unwrap();
        db::upsert_node(&conn, &sample_node(board_id, "b", "参考B")).unwrap();
    }

    // 立草稿：先只连 b
    let draft_id = {
        let conn = database.lock();
        ranmiki_canvas_lib::create_task_draft_in(
            &conn,
            board_id,
            900.0,
            400.0,
            &["b".to_string()],
        )
        .unwrap()
    };
    // 再把 a 连过来 —— 参考顺序应该是 b、a（连的先后）
    {
        let conn = database.lock();
        db::create_edge(&conn, board_id, "a", &draft_id, "参考").unwrap();
        let (_, tasks) = db::get_conversation(&conn, board_id).unwrap();
        assert!(tasks.is_empty(), "草稿节点不该建任务");
        let node = db::get_node(&conn, board_id, &draft_id).unwrap().unwrap();
        assert_eq!(node.kind, "task");
        assert_eq!(node.title, "图片");
        assert!(node.body.is_empty(), "草稿节点提示词是空的");
        assert_eq!((node.x, node.y), (900.0, 400.0));
    }

    let task_id = {
        let conn = database.lock();
        ranmiki_canvas_lib::start_task_draft(&conn, board_id, &draft_id, "换成冬装", "3:4", 1, None)
            .unwrap()
    };
    {
        let conn = database.lock();
        let (_, tasks) = db::get_conversation(&conn, board_id).unwrap();
        let task = tasks.iter().find(|t| t.id == task_id).expect("任务该建出来");
        assert_eq!(task.task_node_id.as_deref(), Some(draft_id.as_str()));
        assert_eq!(
            task.ref_node_ids,
            vec!["b".to_string(), "a".to_string()],
            "入边顺序就是参考图顺序"
        );
        assert_eq!(task.ratio.as_deref(), Some("3:4"));
        assert_eq!(task.status, "pending");
        let node = db::get_node(&conn, board_id, &draft_id).unwrap().unwrap();
        assert_eq!(node.body, "换成冬装");
        assert_eq!(node.prompt.as_deref(), Some("换成冬装"));
        assert_eq!(node.title, "换成冬装");
        assert!(
            ranmiki_canvas_lib::start_task_draft(&conn, board_id, &draft_id, "再来", "1:1", 1, None)
                .is_err(),
            "同一个节点不能起第二次"
        );
    }
}

// --- P020：结果落位 ---------------------------------------------------------

/// 结果落在任务卡**右侧 +40**，不压在任务卡上（草稿生成节点是用户自己摆的）。
#[test]
fn result_lands_right_of_task_card_not_on_it() {
    let dir = tmp_dir("result-anchor");
    let database = Db::open(&dir).unwrap();
    let board_id = "board-result";
    {
        let conn = database.lock();
        db::create_board(&conn, board_id, "结果板", 1).unwrap();
        let mut card = sample_node(board_id, "card", "生成节点");
        card.x = 300.0;
        card.y = 200.0;
        card.w = 240.0;
        db::upsert_node(&conn, &card).unwrap();
    }
    let task = GenTask {
        id: "t1".into(),
        board_id: board_id.into(),
        task_node_id: Some("card".into()),
        status: "pending".into(),
        wake_state: "queued".into(),
        media_type: "image".into(),
        ratio: Some("1:1".into()),
        duration_tier: None,
        count: 1,
        ref_node_ids: vec![],
        result_node_ids: vec![],
        error: None,
        provider: Some("comfy".into()),
        external_task_id: None,
        external_kind: None,
        created_at: 1,
        updated_at: 1,
    };
    let (x, y, _z) = ranmiki_canvas_lib::queue::result_anchor(&database, board_id, &task);
    assert_eq!(x, 300.0 + 240.0 + 40.0, "结果该落在任务卡右侧 +40");
    assert_eq!(y, 200.0, "纵向对齐任务卡");
}

// --- P021：豆包客户端取图 ---------------------------------------------------

/// 结果图判新旧只看稳定 id：签名参数每次重渲染都会变，整串比对会把旧图当新图。
#[test]
fn doubao_gen_image_id_ignores_signature() {
    let a = "https://x/rc_gen_image/abc123~tplv-a.webp?x-signature=AAA&x-expires=1";
    let b = "https://x/rc_gen_image/abc123~tplv-a.webp?x-signature=BBB&x-expires=2";
    assert_eq!(
        ranmiki_canvas_lib::doubao_app::gen_image_id(a),
        ranmiki_canvas_lib::doubao_app::gen_image_id(b),
        "签名变了还是同一张图"
    );
    assert_eq!(ranmiki_canvas_lib::doubao_app::gen_image_id(a), "abc123");
}

/// 下载回来的东西要先确认是图：HTML 错误页 / 空内容不能被当成作品存进画布。
#[test]
fn doubao_downloaded_bytes_must_be_an_image() {
    assert!(!ranmiki_canvas_lib::doubao_app::looks_like_image(
        b"<html><body>403 Forbidden</body></html>"
    ));
    assert!(!ranmiki_canvas_lib::doubao_app::looks_like_image(b""));
    let png = sample_png_pixels(8, 8);
    assert!(ranmiki_canvas_lib::doubao_app::looks_like_image(&png));
}

// --- P023：ComfyUI 多张生成 -------------------------------------------------

fn comfy_test_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|poison| poison.into_inner())
}

struct ComfyEnvGuard;

impl Drop for ComfyEnvGuard {
    fn drop(&mut self) {
        std::env::remove_var("STAR_CANVAS_COMFY_URL");
        std::env::remove_var("STAR_CANVAS_COMFY_POLL_MS");
        std::env::remove_var("STAR_CANVAS_COMFY_TIMEOUT_MS");
    }
}

#[derive(Clone)]
enum MockComfyMode {
    Ok,
    /// 第 n 次 `/prompt`（从 1 起）在 history 里标 error。
    FailOnPrompt(usize),
    /// history 先返回未完成，给取消测试留窗口。
    HoldMs(u64),
}

struct MockComfy {
    base: String,
    seeds: std::sync::Arc<std::sync::Mutex<Vec<i64>>>,
    batch_sizes: std::sync::Arc<std::sync::Mutex<Vec<i64>>>,
    prompt_count: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

fn png_for_seed(seed: i64) -> Vec<u8> {
    let tint = (seed.rem_euclid(200) + 20) as u8;
    let img = image::RgbImage::from_fn(24, 16, |x, y| {
        image::Rgb([tint, (x % 256) as u8, (y % 256) as u8])
    });
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    png
}

fn http_path(req: &str) -> String {
    req.lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("/")
        .to_string()
}

fn http_body(req: &str) -> &str {
    req.split("\r\n\r\n").nth(1).unwrap_or("")
}

fn write_http_text(sock: &mut std::net::TcpStream, status: u16, body: &str) {
    use std::io::Write;
    let resp = format!(
        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = sock.write_all(resp.as_bytes());
}

fn write_http_bytes(sock: &mut std::net::TcpStream, status: u16, bytes: &[u8]) {
    use std::io::Write;
    let header = format!(
        "HTTP/1.1 {status} OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        bytes.len()
    );
    let _ = sock.write_all(header.as_bytes());
    let _ = sock.write_all(bytes);
}

fn extract_seed(workflow: &serde_json::Value) -> i64 {
    workflow
        .pointer("/8/inputs/seed")
        .and_then(|v| v.as_i64())
        .or_else(|| {
            workflow
                .pointer("/14/inputs/noise_seed")
                .and_then(|v| v.as_i64())
        })
        .unwrap_or(0)
}

fn extract_batch_size(workflow: &serde_json::Value) -> i64 {
    workflow
        .pointer("/6/inputs/batch_size")
        .and_then(|v| v.as_i64())
        .or_else(|| {
            workflow
                .pointer("/13/inputs/batch_size")
                .and_then(|v| v.as_i64())
        })
        .unwrap_or(0)
}

fn spawn_comfy(mode: MockComfyMode) -> MockComfy {
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seeds = Arc::new(Mutex::new(Vec::new()));
    let batch_sizes = Arc::new(Mutex::new(Vec::new()));
    let prompt_count = Arc::new(AtomicUsize::new(0));
    let jobs: Arc<Mutex<HashMap<String, (i64, std::time::Instant)>>> =
        Arc::new(Mutex::new(HashMap::new()));

    let seeds_bg = seeds.clone();
    let batch_bg = batch_sizes.clone();
    let count_bg = prompt_count.clone();
    let jobs_bg = jobs.clone();
    std::thread::spawn(move || {
        listener.set_nonblocking(false).ok();
        for incoming in listener.incoming() {
            let Ok(mut sock) = incoming else { continue };
            let req = read_http(&mut sock);
            let path = http_path(&req);
            if path.starts_with("/system_stats") {
                write_http_text(&mut sock, 200, r#"{"system":"mock"}"#);
                continue;
            }
            if path.starts_with("/upload/image") {
                write_http_text(&mut sock, 200, r#"{"name":"ref.png"}"#);
                continue;
            }
            if path.starts_with("/interrupt") {
                write_http_text(&mut sock, 200, r#"{"ok":true}"#);
                continue;
            }
            if path.starts_with("/prompt") {
                let parsed: serde_json::Value =
                    serde_json::from_str(http_body(&req)).unwrap_or(serde_json::Value::Null);
                let workflow = parsed.get("prompt").cloned().unwrap_or(serde_json::Value::Null);
                let seed = extract_seed(&workflow);
                let batch = extract_batch_size(&workflow);
                seeds_bg.lock().unwrap().push(seed);
                batch_bg.lock().unwrap().push(batch);
                let n = count_bg.fetch_add(1, Ordering::SeqCst) + 1;
                let prompt_id = format!("prompt-{n}");
                jobs_bg
                    .lock()
                    .unwrap()
                    .insert(prompt_id.clone(), (seed, std::time::Instant::now()));
                write_http_text(
                    &mut sock,
                    200,
                    &format!(r#"{{"prompt_id":"{prompt_id}"}}"#),
                );
                continue;
            }
            if let Some(prompt_id) = path.strip_prefix("/history/") {
                let prompt_id = prompt_id.split('?').next().unwrap_or(prompt_id);
                let job = jobs_bg.lock().unwrap().get(prompt_id).copied();
                let Some((seed, started)) = job else {
                    write_http_text(&mut sock, 200, "{}");
                    continue;
                };
                let n: usize = prompt_id
                    .trim_start_matches("prompt-")
                    .parse()
                    .unwrap_or(0);
                if let MockComfyMode::FailOnPrompt(fail_at) = mode {
                    if n == fail_at {
                        let body = format!(
                            r#"{{"{prompt_id}":{{"status":{{"status_str":"error","completed":true,"messages":[["execution_error","mock fail"]]}},"outputs":{{}}}}}}"#
                        );
                        write_http_text(&mut sock, 200, &body);
                        continue;
                    }
                }
                if let MockComfyMode::HoldMs(ms) = mode {
                    if started.elapsed() < std::time::Duration::from_millis(ms) {
                        let body = format!(
                            r#"{{"{prompt_id}":{{"status":{{"status_str":"running","completed":false}},"outputs":{{}}}}}}"#
                        );
                        write_http_text(&mut sock, 200, &body);
                        continue;
                    }
                }
                let filename = format!("star_canvas_{seed}.png");
                let body = format!(
                    r#"{{"{prompt_id}":{{"status":{{"status_str":"success","completed":true}},"outputs":{{"10":{{"images":[{{"filename":"{filename}","subfolder":"","type":"output"}}]}}}}}}}}"#
                );
                write_http_text(&mut sock, 200, &body);
                continue;
            }
            if path.starts_with("/view") {
                let filename = path
                    .split("filename=")
                    .nth(1)
                    .unwrap_or("")
                    .split('&')
                    .next()
                    .unwrap_or("");
                let seed = filename
                    .trim_start_matches("star_canvas_")
                    .trim_end_matches(".png")
                    .parse::<i64>()
                    .unwrap_or(0);
                write_http_bytes(&mut sock, 200, &png_for_seed(seed));
                continue;
            }
            write_http_text(&mut sock, 404, r#"{"error":"not found"}"#);
        }
    });

    MockComfy {
        base: format!("http://127.0.0.1:{port}"),
        seeds,
        batch_sizes,
        prompt_count,
    }
}

fn with_comfy_mock<T>(mode: MockComfyMode, f: impl FnOnce(&MockComfy) -> T) -> T {
    let _lock = comfy_test_lock();
    let mock = spawn_comfy(mode);
    std::env::set_var("STAR_CANVAS_COMFY_URL", &mock.base);
    std::env::set_var("STAR_CANVAS_COMFY_POLL_MS", "20");
    std::env::set_var("STAR_CANVAS_COMFY_TIMEOUT_MS", "8000");
    let _env = ComfyEnvGuard;
    f(&mock)
}

fn write_ref_png(database: &Db, board_id: &str, node_id: &str) {
    let png = sample_png_pixels(32, 24);
    let dir = database.data_dir.join("media").join(board_id);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(format!("{node_id}.png")), png).unwrap();
}

fn enqueue_comfy(
    database: &Db,
    board_id: &str,
    prompt: &str,
    count: i64,
    refs: &[String],
) -> (String, String) {
    let enqueued = ranmiki_canvas_lib::enqueue_media_message(
        database,
        board_id,
        prompt,
        refs,
        "image",
        "1:1",
        count,
        "medium",
        Some("comfy"),
        None,
        None,
        None,
    )
    .unwrap();
    (
        enqueued["taskId"].as_str().unwrap().to_string(),
        enqueued["taskNodeId"].as_str().unwrap().to_string(),
    )
}

fn result_nodes(database: &Db, board_id: &str, task_id: &str) -> Vec<CanvasNode> {
    let conn = database.lock();
    let data = db::get_board_data(&conn, board_id).unwrap();
    let mut nodes: Vec<_> = data
        .nodes
        .into_iter()
        .filter(|node| node.task_id.as_deref() == Some(task_id) && node.kind == "image")
        .collect();
    nodes.sort_by(|a, b| a.y.partial_cmp(&b.y).unwrap());
    nodes
}

fn rects_overlap(a: &CanvasNode, b: &CanvasNode) -> bool {
    a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y
}

fn media_files_for_board(database: &Db, board_id: &str) -> Vec<PathBuf> {
    walk_files(&database.data_dir.join("media").join(board_id))
}

#[test]
fn comfy_count_one_matches_single_image_pipeline() {
    with_comfy_mock(MockComfyMode::Ok, |mock| {
        let dir = tmp_dir("comfy-count-1");
        let database = Db::open(&dir).unwrap();
        let board_id = "board-comfy-1";
        {
            let conn = database.lock();
            db::create_board(&conn, board_id, "Comfy 单张", 1).unwrap();
            db::upsert_node(&conn, &sample_node(board_id, "ref-s1", "参考S1")).unwrap();
        }
        write_ref_png(&database, board_id, "ref-s1");

        let (task_id, _) = enqueue_comfy(
            &database,
            board_id,
            "画一张星空",
            1,
            &["ref-s1".into()],
        );
        ranmiki_canvas_lib::queue::run_image_task(&database, &task_id, None).unwrap();

        let conn = database.lock();
        let task = db::get_task(&conn, &task_id).unwrap().unwrap();
        assert_eq!(task.status, "completed", "{:?}", task.error);
        assert_eq!(task.count, 1);
        assert_eq!(task.result_node_ids.len(), 1);
        drop(conn);

        let results = result_nodes(&database, board_id, &task_id);
        assert_eq!(results.len(), 1, "count=1 仍只落 1 个结果节点");
        let node = &results[0];
        assert!(node.image_blob_key.is_some());
        assert!(node.thumb_blob_key.is_some(), "缩略图应落盘");
        let original = media_files_for_board(&database, board_id)
            .into_iter()
            .find(|path| path.file_name().unwrap().to_string_lossy().starts_with(&node.id))
            .expect("原图文件应在 media 目录");
        assert!(original.is_file());
        let thumb = database
            .data_dir
            .join("media")
            .join(board_id)
            .join("thumb")
            .join(format!("{}.webp", node.id));
        assert!(thumb.is_file(), "缩略图文件应存在");

        let conn = database.lock();
        let data = db::get_board_data(&conn, board_id).unwrap();
        assert!(
            data.edges.iter().any(|edge| {
                edge.from_id == "ref-s1" && edge.to_id == node.id && edge.label == "参考"
            }),
            "参考节点应连到结果节点"
        );
        assert_eq!(mock.prompt_count.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(mock.batch_sizes.lock().unwrap().as_slice(), &[1]);
        assert_eq!(mock.seeds.lock().unwrap().len(), 1);
    });
}

#[test]
fn comfy_count_three_lands_distinct_non_overlapping_results() {
    with_comfy_mock(MockComfyMode::Ok, |mock| {
        let dir = tmp_dir("comfy-count-3");
        let database = Db::open(&dir).unwrap();
        let board_id = "board-comfy-3";
        {
            let conn = database.lock();
            db::create_board(&conn, board_id, "Comfy 三张", 1).unwrap();
            db::upsert_node(&conn, &sample_node(board_id, "ref-s1", "参考S1")).unwrap();
        }
        write_ref_png(&database, board_id, "ref-s1");

        let (task_id, task_node_id) = enqueue_comfy(
            &database,
            board_id,
            "画三张",
            3,
            &["ref-s1".into()],
        );
        ranmiki_canvas_lib::queue::run_image_task(&database, &task_id, None).unwrap();

        let conn = database.lock();
        let task = db::get_task(&conn, &task_id).unwrap().unwrap();
        assert_eq!(task.status, "completed", "{:?}", task.error);
        assert_eq!(task.count, 3);
        assert_eq!(task.result_node_ids.len(), 3);
        drop(conn);

        let results = result_nodes(&database, board_id, &task_id);
        assert_eq!(results.len(), 3);
        for (i, node) in results.iter().enumerate() {
            assert_eq!(node.board_id, board_id);
            assert!(node.image_blob_key.is_some());
            assert!(node.thumb_blob_key.is_some());
            if i == 0 {
                assert_eq!(node.title, "生成结果");
            } else {
                assert_eq!(node.title, format!("生成结果 {}", i + 1));
            }
        }
        for i in 0..results.len() {
            for j in (i + 1)..results.len() {
                assert!(
                    !rects_overlap(&results[i], &results[j]),
                    "结果节点不能重叠: {} vs {}",
                    results[i].id,
                    results[j].id
                );
            }
        }

        let conn = database.lock();
        let data = db::get_board_data(&conn, board_id).unwrap();
        for node in &results {
            assert!(
                data.edges.iter().any(|edge| {
                    edge.from_id == "ref-s1" && edge.to_id == node.id && edge.label == "参考"
                }),
                "每张结果都要有血缘边"
            );
        }
        let task_node = data.nodes.iter().find(|n| n.id == task_node_id).unwrap();
        assert!(
            results.iter().all(|node| node.x >= task_node.x),
            "结果应落在任务卡附近而不是跑到别的板"
        );
        drop(conn);

        let seeds = mock.seeds.lock().unwrap().clone();
        assert_eq!(seeds.len(), 3, "应提交 3 次，每次一个种子");
        assert_eq!(seeds[1], seeds[0] + 1);
        assert_eq!(seeds[2], seeds[0] + 2);
        assert_eq!(mock.batch_sizes.lock().unwrap().as_slice(), &[1, 1, 1]);

        let mut blobs = Vec::new();
        for node in &results {
            let bytes = ranmiki_canvas_lib::media::read_blob(
                &database.data_dir,
                node.image_blob_key.as_deref().unwrap(),
            )
            .unwrap();
            blobs.push(bytes);
        }
        assert_ne!(blobs[0], blobs[1]);
        assert_ne!(blobs[1], blobs[2]);
        assert_ne!(blobs[0], blobs[2]);
    });
}

#[test]
fn comfy_midway_failure_marks_failed_without_orphans() {
    with_comfy_mock(MockComfyMode::FailOnPrompt(2), |_mock| {
        let dir = tmp_dir("comfy-fail-mid");
        let database = Db::open(&dir).unwrap();
        let board_id = "board-comfy-fail";
        {
            let conn = database.lock();
            db::create_board(&conn, board_id, "Comfy 中途失败", 1).unwrap();
        }
        let (task_id, task_node_id) =
            enqueue_comfy(&database, board_id, "会失败的三张", 3, &[]);
        ranmiki_canvas_lib::queue::run_image_task(&database, &task_id, None).unwrap();

        let conn = database.lock();
        let task = db::get_task(&conn, &task_id).unwrap().unwrap();
        assert_eq!(task.status, "failed");
        assert!(
            task.error.as_deref().unwrap_or("").contains("ComfyUI"),
            "失败原因应保留: {:?}",
            task.error
        );
        assert!(task.result_node_ids.is_empty());
        let data = db::get_board_data(&conn, board_id).unwrap();
        assert_eq!(data.nodes.len(), 1, "只该留下任务卡");
        assert_eq!(data.nodes[0].id, task_node_id);
        assert!(data.edges.is_empty());
        drop(conn);

        let leftovers: Vec<_> = media_files_for_board(&database, board_id)
            .into_iter()
            .filter(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("gen-")
            })
            .collect();
        assert!(
            leftovers.is_empty(),
            "失败后不能留下结果媒体: {leftovers:?}"
        );
    });
}

#[test]
fn comfy_count_clamps_non_positive_and_too_large() {
    assert_eq!(ranmiki_canvas_lib::comfy::clamp_count(0), 1);
    assert_eq!(ranmiki_canvas_lib::comfy::clamp_count(-3), 1);
    assert_eq!(ranmiki_canvas_lib::comfy::clamp_count(99), 8);

    with_comfy_mock(MockComfyMode::Ok, |mock| {
        let dir = tmp_dir("comfy-clamp");
        let database = Db::open(&dir).unwrap();
        let board_id = "board-comfy-clamp";
        {
            let conn = database.lock();
            db::create_board(&conn, board_id, "Comfy 夹取", 1).unwrap();
        }

        let (low_id, _) = enqueue_comfy(&database, board_id, "零张应收成一张", 0, &[]);
        {
            let conn = database.lock();
            let task = db::get_task(&conn, &low_id).unwrap().unwrap();
            assert_eq!(task.count, 1, "count<=0 应写成 1");
        }
        ranmiki_canvas_lib::queue::run_image_task(&database, &low_id, None).unwrap();
        assert_eq!(result_nodes(&database, board_id, &low_id).len(), 1);

        let (high_id, _) = enqueue_comfy(&database, board_id, "太多应收成上限", 99, &[]);
        {
            let conn = database.lock();
            let task = db::get_task(&conn, &high_id).unwrap().unwrap();
            assert_eq!(task.count, 8, "过大 count 应收到上限 8");
        }
        ranmiki_canvas_lib::queue::run_image_task(&database, &high_id, None).unwrap();
        assert_eq!(result_nodes(&database, board_id, &high_id).len(), 8);
        assert_eq!(
            mock.prompt_count.load(std::sync::atomic::Ordering::SeqCst),
            9,
            "1 + 8 次提交"
        );
    });
}

#[test]
fn comfy_cancel_between_iterations_leaves_no_result_nodes() {
    with_comfy_mock(MockComfyMode::HoldMs(250), |_mock| {
        let dir = tmp_dir("comfy-cancel");
        let database = Db::open(&dir).unwrap();
        let board_id = "board-comfy-cancel";
        {
            let conn = database.lock();
            db::create_board(&conn, board_id, "Comfy 取消", 1).unwrap();
        }
        let (task_id, _) = enqueue_comfy(&database, board_id, "取消多张", 3, &[]);
        let db_bg = database.clone();
        let task_bg = task_id.clone();
        let handle = std::thread::spawn(move || {
            ranmiki_canvas_lib::queue::run_image_task(&db_bg, &task_bg, None)
        });

        let started = std::time::Instant::now();
        loop {
            let status = {
                let conn = database.lock();
                db::get_task(&conn, &task_id)
                    .unwrap()
                    .map(|task| task.status)
                    .unwrap_or_default()
            };
            if status == "generating" || started.elapsed() > std::time::Duration::from_secs(3) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        {
            let conn = database.lock();
            let mut task = db::get_task(&conn, &task_id).unwrap().unwrap();
            task.status = "cancelled".into();
            db::upsert_task(&conn, &task).unwrap();
        }
        handle.join().unwrap().unwrap();

        let conn = database.lock();
        let task = db::get_task(&conn, &task_id).unwrap().unwrap();
        assert_eq!(task.status, "cancelled");
        assert!(task.result_node_ids.is_empty());
        drop(conn);
        assert!(result_nodes(&database, board_id, &task_id).is_empty());
    });
}

#[test]
fn draft_task_stores_clamped_count() {
    let dir = tmp_dir("draft-count");
    let database = Db::open(&dir).unwrap();
    let board_id = "board-draft-count";
    let draft_id = {
        let conn = database.lock();
        db::create_board(&conn, board_id, "草稿数量", 1).unwrap();
        ranmiki_canvas_lib::create_task_draft_in(&conn, board_id, 10.0, 10.0, &[]).unwrap()
    };
    let task_id = {
        let conn = database.lock();
        ranmiki_canvas_lib::start_task_draft(
            &conn, board_id, &draft_id, "草稿三张", "1:1", 3, None,
        )
        .unwrap()
    };
    let conn = database.lock();
    let task = db::get_task(&conn, &task_id).unwrap().unwrap();
    assert_eq!(task.count, 3);
    assert_eq!(task.provider.as_deref(), Some("comfy"));
}

// --- P024：Seedance 异步视频通道 -------------------------------------------

fn video_test_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|poison| poison.into_inner())
}

struct VideoEnvGuard;

impl Drop for VideoEnvGuard {
    fn drop(&mut self) {
        std::env::remove_var("STAR_CANVAS_ARK_BASE");
        std::env::remove_var("STAR_CANVAS_ARK_VIDEO_POLL_MS");
        std::env::remove_var("STAR_CANVAS_ARK_VIDEO_TIMEOUT_MS");
        std::env::remove_var("STAR_CANVAS_ARK_VIDEO_MODEL");
    }
}

#[derive(Clone, Copy)]
enum MockArkVideoMode {
    Ok,
    Failed,
    Expired,
    HtmlDownload,
    HoldRunning,
}

struct MockArkVideo {
    base: String,
    last_create_body: std::sync::Arc<std::sync::Mutex<String>>,
    poll_count: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

fn sample_mp4() -> Vec<u8> {
    // 最小可识别的 ISO BMFF：size + `ftyp` + brand `isom`
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&24u32.to_be_bytes());
    bytes.extend_from_slice(b"ftyp");
    bytes.extend_from_slice(b"isom");
    bytes.extend_from_slice(&0u32.to_be_bytes());
    bytes.extend_from_slice(b"isom");
    bytes.extend_from_slice(b"mp4-bytes-for-p024");
    bytes
}

fn spawn_ark_video(mode: MockArkVideoMode) -> MockArkVideo {
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let last_create_body = Arc::new(Mutex::new(String::new()));
    let poll_count = Arc::new(AtomicUsize::new(0));
    let body_bg = last_create_body.clone();
    let poll_bg = poll_count.clone();
    let base = format!("http://127.0.0.1:{port}");
    let base_bg = base.clone();

    std::thread::spawn(move || {
        for incoming in listener.incoming() {
            let Ok(mut sock) = incoming else { continue };
            let req = read_http(&mut sock);
            let path = http_path(&req);
            let method = req
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().next())
                .unwrap_or("GET");
            if method == "POST" && path.starts_with("/contents/generations/tasks") {
                *body_bg.lock().unwrap() = http_body(&req).to_string();
                write_http_text(&mut sock, 200, r#"{"id":"cgt-mock-p024"}"#);
                continue;
            }
            if method == "GET" && path.starts_with("/contents/generations/tasks/") {
                let n = poll_bg.fetch_add(1, Ordering::SeqCst);
                let payload = match mode {
                    MockArkVideoMode::Failed => {
                        r#"{"id":"cgt-mock-p024","status":"failed","error":{"code":"InternalError","message":"mock video failed ark-secret-fixture-key"}}"#.to_string()
                    }
                    MockArkVideoMode::Expired => {
                        r#"{"id":"cgt-mock-p024","status":"expired","error":{"code":"Expired","message":"mock video expired"}}"#.to_string()
                    }
                    MockArkVideoMode::HoldRunning => {
                        r#"{"id":"cgt-mock-p024","status":"running"}"#.to_string()
                    }
                    MockArkVideoMode::Ok | MockArkVideoMode::HtmlDownload => {
                        if n == 0 {
                            r#"{"id":"cgt-mock-p024","status":"queued"}"#.to_string()
                        } else if n == 1 {
                            r#"{"id":"cgt-mock-p024","status":"running"}"#.to_string()
                        } else {
                            format!(
                                r#"{{"id":"cgt-mock-p024","status":"succeeded","duration":10,"content":{{"video_url":"{base_bg}/video.mp4"}}}}"#
                            )
                        }
                    }
                };
                write_http_text(&mut sock, 200, &payload);
                continue;
            }
            if path.starts_with("/video.mp4") {
                if matches!(mode, MockArkVideoMode::HtmlDownload) {
                    write_http_text(
                        &mut sock,
                        200,
                        "<html><body>not a video ark-secret-fixture-key</body></html>",
                    );
                } else {
                    write_http_bytes(&mut sock, 200, &sample_mp4());
                }
                continue;
            }
            write_http_text(&mut sock, 404, r#"{"error":{"message":"not found"}}"#);
        }
    });

    MockArkVideo {
        base,
        last_create_body,
        poll_count,
    }
}

fn with_ark_video_mock<T>(mode: MockArkVideoMode, f: impl FnOnce(&MockArkVideo) -> T) -> T {
    let _lock = video_test_lock();
    let mock = spawn_ark_video(mode);
    std::env::set_var("STAR_CANVAS_ARK_BASE", &mock.base);
    std::env::set_var("STAR_CANVAS_ARK_VIDEO_POLL_MS", "20");
    std::env::set_var("STAR_CANVAS_ARK_VIDEO_TIMEOUT_MS", "8000");
    std::env::set_var("STAR_CANVAS_ARK_VIDEO_MODEL", "doubao-seedance-2-0-260128");
    let _env = VideoEnvGuard;
    f(&mock)
}

fn enqueue_video(
    database: &Db,
    board_id: &str,
    prompt: &str,
    refs: &[String],
    ratio: &str,
    duration_tier: &str,
    channel: Option<&str>,
) -> (String, String) {
    let enqueued = ranmiki_canvas_lib::enqueue_media_message(
        database,
        board_id,
        prompt,
        refs,
        "video",
        ratio,
        1,
        duration_tier,
        channel,
        None,
        None,
        None,
    )
    .unwrap();
    (
        enqueued["taskId"].as_str().unwrap().to_string(),
        enqueued["taskNodeId"].as_str().unwrap().to_string(),
    )
}

fn video_result_nodes(database: &Db, board_id: &str, task_id: &str) -> Vec<CanvasNode> {
    let conn = database.lock();
    let data = db::get_board_data(&conn, board_id).unwrap();
    data.nodes
        .into_iter()
        .filter(|node| node.task_id.as_deref() == Some(task_id) && node.kind == "video")
        .collect()
}

#[test]
fn seedance_async_video_lands_node_on_originating_board() {
    with_ark_video_mock(MockArkVideoMode::Ok, |mock| {
        let dir = tmp_dir("seedance-ok");
        let database = Db::open(&dir).unwrap();
        ranmiki_canvas_lib::secrets::seal_ark(&dir, "ark-secret-fixture-key").unwrap();
        let board_id = "board-video-ok";
        {
            let conn = database.lock();
            db::create_board(&conn, board_id, "视频板", 1).unwrap();
            db::upsert_node(&conn, &sample_node(board_id, "ref-s1", "参考S1")).unwrap();
        }
        write_ref_png(&database, board_id, "ref-s1");

        let (task_id, task_node_id) = enqueue_video(
            &database,
            board_id,
            "星空裙转身",
            &["ref-s1".into()],
            "9:16",
            "medium",
            Some("comfy"),
        );
        {
            // 对话抽屉发起的任务卡在原点时，result_anchor 会退回「板内最右侧」。
            // 挪开原点，才能核对 P020 的「任务卡右侧 +40」。
            let conn = database.lock();
            let mut task_node = db::get_node(&conn, board_id, &task_node_id).unwrap().unwrap();
            task_node.x = 300.0;
            task_node.y = 200.0;
            db::upsert_node(&conn, &task_node).unwrap();
        }
        ranmiki_canvas_lib::queue::run_image_task(&database, &task_id, None).unwrap();

        let conn = database.lock();
        let task = db::get_task(&conn, &task_id).unwrap().unwrap();
        assert_eq!(task.status, "completed");
        assert_eq!(task.media_type, "video");
        assert_eq!(task.provider.as_deref(), Some("doubao"));
        assert_eq!(task.result_node_ids.len(), 1);
        let node_id = &task.result_node_ids[0];
        let node = db::get_node(&conn, board_id, node_id).unwrap().unwrap();
        assert_eq!(node.kind, "video");
        assert_eq!(node.mime.as_deref(), Some("video/mp4"));
        assert_eq!(node.duration_sec, Some(10.0));
        assert_eq!(node.natural_w, Some(720));
        assert_eq!(node.natural_h, Some(1280));
        let task_node = db::get_node(&conn, board_id, &task_node_id).unwrap().unwrap();
        assert!(
            (node.x - (task_node.x + task_node.w + 40.0)).abs() < 0.1,
            "结果该落在任务卡右侧 +40"
        );
        let data = db::get_board_data(&conn, board_id).unwrap();
        assert!(
            data.edges
                .iter()
                .any(|edge| edge.from_id == "ref-s1" && edge.to_id == *node_id && edge.label == "参考"),
            "参考图到视频结果要有血缘边"
        );
        drop(conn);

        let key = node.image_blob_key.clone().unwrap();
        assert!(key.ends_with(".mp4"), "视频该落成 mp4: {key}");
        let bytes = fs::read(database.data_dir.join("media").join(&key)).unwrap();
        assert!(ranmiki_canvas_lib::seedance::looks_like_video(&bytes));
        assert!(mock.poll_count.load(std::sync::atomic::Ordering::SeqCst) >= 3);
    });
}

#[test]
fn seedance_reference_images_keep_slot_order_and_roles() {
    with_ark_video_mock(MockArkVideoMode::Ok, |mock| {
        let dir = tmp_dir("seedance-refs");
        let database = Db::open(&dir).unwrap();
        ranmiki_canvas_lib::secrets::seal_ark(&dir, "ark-secret-fixture-key").unwrap();
        let board_id = "board-video-refs";
        {
            let conn = database.lock();
            db::create_board(&conn, board_id, "参考顺序", 1).unwrap();
            db::upsert_node(&conn, &sample_node(board_id, "ref-a", "图A")).unwrap();
            db::upsert_node(&conn, &sample_node(board_id, "ref-b", "图B")).unwrap();
        }
        let dir_media = database.data_dir.join("media").join(board_id);
        fs::create_dir_all(&dir_media).unwrap();
        fs::write(dir_media.join("ref-a.png"), sample_png_pixels(32, 24)).unwrap();
        fs::write(dir_media.join("ref-b.png"), sample_png_pixels(20, 28)).unwrap();

        let (task_id, _) = enqueue_video(
            &database,
            board_id,
            "图1走到图2",
            &["ref-a".into(), "ref-b".into()],
            "16:9",
            "short",
            Some("doubao"),
        );
        ranmiki_canvas_lib::queue::run_image_task(&database, &task_id, None).unwrap();

        let body = mock.last_create_body.lock().unwrap().clone();
        let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
        let content = parsed["content"].as_array().expect("content 该是数组");
        assert_eq!(content[0]["type"], "text");
        assert_eq!(content[1]["type"], "image_url");
        assert_eq!(content[1]["role"], "first_frame");
        assert_eq!(content[2]["type"], "image_url");
        assert_eq!(content[2]["role"], "last_frame");
        assert_eq!(parsed["duration"], 5);
        assert_eq!(parsed["ratio"], "16:9");
        assert_eq!(parsed["watermark"], false);
        let first = content[1]["image_url"]["url"].as_str().unwrap();
        let second = content[2]["image_url"]["url"].as_str().unwrap();
        assert!(first.starts_with("data:image/"));
        assert!(second.starts_with("data:image/"));
        assert_ne!(first, second, "两张参考图字节不同，data URI 也不该一样");
    });
}

#[test]
fn seedance_missing_key_marks_failed_without_orphans() {
    with_ark_video_mock(MockArkVideoMode::Ok, |_mock| {
        let dir = tmp_dir("seedance-nokey");
        let database = Db::open(&dir).unwrap();
        let board_id = "board-video-nokey";
        {
            let conn = database.lock();
            db::create_board(&conn, board_id, "没密钥", 1).unwrap();
        }
        let (task_id, _) = enqueue_video(
            &database,
            board_id,
            "没有密钥",
            &[],
            "1:1",
            "medium",
            Some("doubao-app"),
        );
        ranmiki_canvas_lib::queue::run_image_task(&database, &task_id, None).unwrap();
        let conn = database.lock();
        let task = db::get_task(&conn, &task_id).unwrap().unwrap();
        assert_eq!(task.status, "failed");
        assert!(
            task.error.as_deref().unwrap_or("").contains("密钥"),
            "缺密钥要说清楚: {:?}",
            task.error
        );
        drop(conn);
        assert!(video_result_nodes(&database, board_id, &task_id).is_empty());
        assert!(
            media_files_for_board(&database, board_id)
                .iter()
                .all(|path| path.extension().and_then(|e| e.to_str()) != Some("mp4")),
            "失败不能留下 mp4"
        );
    });
}

#[test]
fn seedance_failed_and_expired_redact_key_and_leave_no_orphans() {
    for mode in [MockArkVideoMode::Failed, MockArkVideoMode::Expired] {
        with_ark_video_mock(mode, |_mock| {
            let dir = tmp_dir("seedance-fail");
            let database = Db::open(&dir).unwrap();
            ranmiki_canvas_lib::secrets::seal_ark(&dir, "ark-secret-fixture-key").unwrap();
            let board_id = "board-video-fail";
            {
                let conn = database.lock();
                db::create_board(&conn, board_id, "失败", 1).unwrap();
            }
            let (task_id, _) = enqueue_video(
                &database,
                board_id,
                "会失败",
                &[],
                "16:9",
                "long",
                Some("doubao"),
            );
            ranmiki_canvas_lib::queue::run_image_task(&database, &task_id, None).unwrap();
            let conn = database.lock();
            let task = db::get_task(&conn, &task_id).unwrap().unwrap();
            assert_eq!(task.status, "failed");
            let err = task.error.clone().unwrap_or_default();
            assert!(!err.contains("ark-secret-fixture-key"), "错误里不能出现明文密钥: {err}");
            assert!(
                err.contains("mock video failed") || err.contains("mock video expired") || err.contains("expired") || err.contains("failed"),
                "失败原因要留下来: {err}"
            );
            drop(conn);
            assert!(video_result_nodes(&database, board_id, &task_id).is_empty());
        });
    }
}

#[test]
fn seedance_html_download_is_rejected() {
    with_ark_video_mock(MockArkVideoMode::HtmlDownload, |_mock| {
        let dir = tmp_dir("seedance-html");
        let database = Db::open(&dir).unwrap();
        ranmiki_canvas_lib::secrets::seal_ark(&dir, "ark-secret-fixture-key").unwrap();
        let board_id = "board-video-html";
        {
            let conn = database.lock();
            db::create_board(&conn, board_id, "假视频", 1).unwrap();
        }
        let (task_id, _) = enqueue_video(
            &database,
            board_id,
            "下载到网页",
            &[],
            "16:9",
            "medium",
            Some("doubao"),
        );
        ranmiki_canvas_lib::queue::run_image_task(&database, &task_id, None).unwrap();
        let conn = database.lock();
        let task = db::get_task(&conn, &task_id).unwrap().unwrap();
        assert_eq!(task.status, "failed");
        let err = task.error.clone().unwrap_or_default();
        assert!(!err.contains("ark-secret-fixture-key"));
        drop(conn);
        assert!(video_result_nodes(&database, board_id, &task_id).is_empty());
        assert!(
            media_files_for_board(&database, board_id)
                .iter()
                .all(|path| path.extension().and_then(|e| e.to_str()) != Some("mp4"))
        );
    });
}

#[test]
fn seedance_cancel_during_polling_writes_nothing() {
    with_ark_video_mock(MockArkVideoMode::HoldRunning, |_mock| {
        let dir = tmp_dir("seedance-cancel");
        let database = Db::open(&dir).unwrap();
        ranmiki_canvas_lib::secrets::seal_ark(&dir, "ark-secret-fixture-key").unwrap();
        let board_id = "board-video-cancel";
        {
            let conn = database.lock();
            db::create_board(&conn, board_id, "取消", 1).unwrap();
        }
        let (task_id, _) = enqueue_video(
            &database,
            board_id,
            "取消轮询",
            &[],
            "16:9",
            "medium",
            Some("doubao"),
        );
        let db_bg = database.clone();
        let task_bg = task_id.clone();
        let handle = std::thread::spawn(move || {
            ranmiki_canvas_lib::queue::run_image_task(&db_bg, &task_bg, None)
        });

        let started = std::time::Instant::now();
        loop {
            let status = {
                let conn = database.lock();
                db::get_task(&conn, &task_id)
                    .unwrap()
                    .map(|task| task.status)
                    .unwrap_or_default()
            };
            if status == "generating" || started.elapsed() > std::time::Duration::from_secs(3) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        {
            let conn = database.lock();
            let mut task = db::get_task(&conn, &task_id).unwrap().unwrap();
            task.status = "cancelled".into();
            db::upsert_task(&conn, &task).unwrap();
        }
        handle.join().unwrap().unwrap();

        let conn = database.lock();
        let task = db::get_task(&conn, &task_id).unwrap().unwrap();
        assert_eq!(task.status, "cancelled");
        assert!(task.result_node_ids.is_empty());
        drop(conn);
        assert!(video_result_nodes(&database, board_id, &task_id).is_empty());
        assert!(
            media_files_for_board(&database, board_id)
                .iter()
                .all(|path| path.extension().and_then(|e| e.to_str()) != Some("mp4"))
        );
    });
}

#[test]
fn seedance_downloaded_bytes_must_look_like_video() {
    assert!(!ranmiki_canvas_lib::seedance::looks_like_video(b""));
    assert!(!ranmiki_canvas_lib::seedance::looks_like_video(
        b"<html><body>403 Forbidden</body></html>"
    ));
    assert!(ranmiki_canvas_lib::seedance::looks_like_video(&sample_mp4()));
}

fn write_board_media(database: &Db, board_id: &str, node_id: &str, png: &[u8], webp: &[u8]) {
    let orig = database
        .data_dir
        .join("media")
        .join(board_id)
        .join(format!("{node_id}.png"));
    let thumb = database
        .data_dir
        .join("media")
        .join(board_id)
        .join("thumb")
        .join(format!("{node_id}.webp"));
    fs::create_dir_all(orig.parent().unwrap()).unwrap();
    fs::create_dir_all(thumb.parent().unwrap()).unwrap();
    fs::write(orig, png).unwrap();
    fs::write(thumb, webp).unwrap();
}

fn count_table(database: &Db, table: &str) -> i64 {
    let conn = database.lock();
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

fn media_file_count(dir: &Path) -> usize {
    fn walk(path: &Path, n: &mut usize) {
        let Ok(entries) = fs::read_dir(path) else { return };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                walk(&p, n);
            } else if p.is_file() {
                *n += 1;
            }
        }
    }
    let mut n = 0;
    walk(&dir.join("media"), &mut n);
    n
}

fn seed_linked_board(database: &Db, board_id: &str, title: &str) {
    let conn = database.lock();
    db::create_board(&conn, board_id, title, 1000).unwrap();
    let mut n1 = sample_node(board_id, "n1", "基准图");
    n1.group_id = Some("g1".into());
    n1.ref_node_ids = vec!["n2".into()];
    n1.stack_id = Some("stack-a".into());
    let mut n2 = sample_node(board_id, "n2", "参考图");
    n2.group_id = Some("g1".into());
    n2.image_blob_key = Some(format!("{board_id}/n2.png"));
    n2.thumb_blob_key = Some(format!("{board_id}/thumb/n2.webp"));
    db::upsert_node(&conn, &n1).unwrap();
    db::upsert_node(&conn, &n2).unwrap();
    db::upsert_edge(
        &conn,
        &CanvasEdge {
            id: "e1".into(),
            board_id: board_id.into(),
            from_id: "n1".into(),
            to_id: "n2".into(),
            label: "参考".into(),
        },
    )
    .unwrap();
    db::upsert_group(
        &conn,
        &CanvasGroup {
            id: "g1".into(),
            board_id: board_id.into(),
            title: "设定组".into(),
            color: "#9b8cf2".into(),
            x: 0.0,
            y: 0.0,
            w: 400.0,
            h: 300.0,
            items: vec!["n1".into(), "n2".into()],
        },
    )
    .unwrap();
    drop(conn);
    write_board_media(database, board_id, "n1", b"PNG-N1-ORIGINAL", b"WEBP-N1-THUMB");
    write_board_media(database, board_id, "n2", b"PNG-N2-ORIGINAL", b"WEBP-N2-THUMB");
}

/// P026：复制画布要重映射全部内部 id，媒体独立拷贝；删原板不影响副本。
#[test]
fn duplicate_board_remaps_ids_and_isolates_media() {
    let dir = tmp_dir("p026-dup");
    let database = Db::open(&dir).unwrap();
    seed_linked_board(&database, "board-src", "星空原稿");

    let copied = board_io::duplicate_board(&database, "board-src", None, 2000).unwrap();
    assert_ne!(copied.id, "board-src");
    assert_eq!(copied.title, "星空原稿 副本");

    let (src, dst) = {
        let conn = database.lock();
        (
            db::get_board_data(&conn, "board-src").unwrap(),
            db::get_board_data(&conn, &copied.id).unwrap(),
        )
    };
    assert_eq!(dst.nodes.len(), src.nodes.len());
    assert_eq!(dst.edges.len(), src.edges.len());
    assert_eq!(dst.groups.len(), src.groups.len());

    let src_node_ids: std::collections::HashSet<_> = src.nodes.iter().map(|n| n.id.clone()).collect();
    let src_edge_ids: std::collections::HashSet<_> = src.edges.iter().map(|e| e.id.clone()).collect();
    let src_group_ids: std::collections::HashSet<_> =
        src.groups.iter().map(|g| g.id.clone()).collect();
    for node in &dst.nodes {
        assert!(!src_node_ids.contains(&node.id), "节点 id 必须重映射");
        assert_eq!(node.board_id, copied.id);
        let image = node.image_blob_key.as_deref().unwrap();
        let thumb = node.thumb_blob_key.as_deref().unwrap();
        assert!(image.starts_with(&format!("{}/", copied.id)));
        assert!(thumb.starts_with(&format!("{}/thumb/", copied.id)));
        assert_ne!(image, format!("board-src/{}.png", node.id));
        let image_bytes = fs::read(dir.join("media").join(image)).unwrap();
        let thumb_bytes = fs::read(dir.join("media").join(thumb)).unwrap();
        if node.title == "基准图" {
            assert_eq!(image_bytes, b"PNG-N1-ORIGINAL");
            assert_eq!(thumb_bytes, b"WEBP-N1-THUMB");
        } else {
            assert_eq!(image_bytes, b"PNG-N2-ORIGINAL");
            assert_eq!(thumb_bytes, b"WEBP-N2-THUMB");
        }
        if let Some(gid) = &node.group_id {
            assert!(!src_group_ids.contains(gid));
            assert_eq!(gid, &dst.groups[0].id);
        }
        for rid in &node.ref_node_ids {
            assert!(!src_node_ids.contains(rid));
        }
    }
    for edge in &dst.edges {
        assert!(!src_edge_ids.contains(&edge.id));
        assert_eq!(edge.board_id, copied.id);
        assert!(dst.nodes.iter().any(|n| n.id == edge.from_id));
        assert!(dst.nodes.iter().any(|n| n.id == edge.to_id));
        assert_eq!(edge.label, "参考");
    }
    assert!(!src_group_ids.contains(&dst.groups[0].id));
    assert_eq!(dst.groups[0].items.len(), 2);
    for item in &dst.groups[0].items {
        assert!(dst.nodes.iter().any(|n| n.id == *item));
    }

    ranmiki_canvas_lib::remove_board(&database, "board-src").unwrap();
    {
        let conn = database.lock();
        assert!(db::get_board_data(&conn, "board-src").is_err());
        let still = db::get_board_data(&conn, &copied.id).unwrap();
        assert_eq!(still.nodes.len(), 2);
        assert_eq!(still.edges.len(), 1);
        assert_eq!(still.groups.len(), 1);
    }
    assert!(!dir.join("media").join("board-src").exists());
    for node in &dst.nodes {
        let image = node.image_blob_key.as_deref().unwrap();
        let thumb = node.thumb_blob_key.as_deref().unwrap();
        assert!(dir.join("media").join(image).is_file());
        assert!(dir.join("media").join(thumb).is_file());
    }
}

/// 复制时媒体缺失必须整单回滚，不留新板行或孤儿目录。
#[test]
fn duplicate_board_rolls_back_when_media_missing() {
    let dir = tmp_dir("p026-dup-miss");
    let database = Db::open(&dir).unwrap();
    {
        let conn = database.lock();
        db::create_board(&conn, "board-miss", "缺图", 1).unwrap();
        db::upsert_node(&conn, &sample_node("board-miss", "n1", "缺图节点")).unwrap();
    }
    let boards_before = count_table(&database, "boards");
    let nodes_before = count_table(&database, "nodes");
    let err = board_io::duplicate_board(&database, "board-miss", None, 2).unwrap_err();
    assert!(err.contains("缺失"), "{err}");
    assert_eq!(count_table(&database, "boards"), boards_before);
    assert_eq!(count_table(&database, "nodes"), nodes_before);
    if dir.join("media").exists() {
        let media_dirs: Vec<_> = fs::read_dir(dir.join("media"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert!(
            media_dirs
                .iter()
                .all(|name| name == "board-miss" || name.starts_with('_')),
            "失败后不应留下新板媒体目录: {media_dirs:?}"
        );
    }
}

/// P026：导出再导入必须得到新板，媒体字节一致，归档不含密钥或 settings.json。
#[test]
fn export_import_board_round_trip_creates_new_board() {
    let dir = tmp_dir("p026-round");
    let database = Db::open(&dir).unwrap();
    seed_linked_board(&database, "board-src", "可导出板");
    fs::write(dir.join("settings.json"), br#"{"defaultChannel":"comfy"}"#).unwrap();
    fs::write(dir.join("deepseek.dpapi"), b"secret-bytes").unwrap();
    {
        let conn = database.lock();
        db::create_board(&conn, "board-other", "另一张板", 3).unwrap();
        db::upsert_node(&conn, &sample_node("board-other", "ox", "别人的图")).unwrap();
    }
    write_board_media(&database, "board-other", "ox", b"OTHER-PNG", b"OTHER-WEBP");

    let archive = dir.join("out.ranmiki-board.zip");
    let info = board_io::export_board(&database, "board-src", &archive, 4000).unwrap();
    assert!(info.bytes > 0);
    let names = board_io::list_archive_names(&archive).unwrap();
    assert!(names.iter().any(|n| n == "manifest.json"));
    assert!(names.iter().all(|n| n == "manifest.json" || n.starts_with("media/")));
    assert!(!names.iter().any(|n| n.contains("settings.json")));
    assert!(!names.iter().any(|n| n.to_ascii_lowercase().contains("dpapi")));
    assert!(!names.iter().any(|n| n.contains("board-other")));
    assert!(!names.iter().any(|n| n.contains("star-canvas.sqlite3")));

    let imported = board_io::import_board(&database, &archive, 5000).unwrap();
    assert_ne!(imported.id, "board-src");
    assert_eq!(imported.title, "可导出板");

    let (src, dst) = {
        let conn = database.lock();
        (
            db::get_board_data(&conn, "board-src").unwrap(),
            db::get_board_data(&conn, &imported.id).unwrap(),
        )
    };
    assert_eq!(src.nodes.len(), 2, "导入不得覆盖原板");
    assert_eq!(dst.nodes.len(), 2);
    assert_eq!(dst.edges.len(), 1);
    assert_eq!(dst.groups.len(), 1);
    assert_eq!(dst.edges[0].label, "参考");
    assert_eq!(dst.groups[0].title, "设定组");
    for node in &dst.nodes {
        assert_ne!(node.id, "n1");
        assert_ne!(node.id, "n2");
        let image = node.image_blob_key.as_deref().unwrap();
        let thumb = node.thumb_blob_key.as_deref().unwrap();
        assert!(image.starts_with(&format!("{}/", imported.id)));
        let image_bytes = fs::read(dir.join("media").join(image)).unwrap();
        let thumb_bytes = fs::read(dir.join("media").join(thumb)).unwrap();
        if node.title == "基准图" {
            assert_eq!(image_bytes, b"PNG-N1-ORIGINAL");
            assert_eq!(thumb_bytes, b"WEBP-N1-THUMB");
        } else {
            assert_eq!(image_bytes, b"PNG-N2-ORIGINAL");
            assert_eq!(thumb_bytes, b"WEBP-N2-THUMB");
        }
    }

    let imported_again = board_io::import_board(&database, &archive, 6000).unwrap();
    assert_ne!(imported_again.id, imported.id);
    assert_ne!(imported_again.id, "board-src");
    assert_eq!(count_table(&database, "boards"), 4);
}

fn assert_import_rejected_clean(database: &Db, dir: &Path, archive: &Path) {
    let boards = count_table(database, "boards");
    let nodes = count_table(database, "nodes");
    let media_before = media_file_count(dir);
    let err = board_io::import_board(database, archive, 9).unwrap_err();
    assert!(!err.is_empty());
    assert_eq!(count_table(database, "boards"), boards);
    assert_eq!(count_table(database, "nodes"), nodes);
    assert_eq!(media_file_count(dir), media_before);
}

/// 非法归档必须干净失败：坏 zip、坏 JSON / 不支持版本、路径穿越。
#[test]
fn import_board_rejects_invalid_archives_without_residue() {
    let dir = tmp_dir("p026-bad");
    let database = Db::open(&dir).unwrap();
    {
        let conn = database.lock();
        db::create_board(&conn, "keep", "保留板", 1).unwrap();
    }

    let corrupt = dir.join("corrupt.zip");
    fs::write(&corrupt, b"this is not a zip file").unwrap();
    assert_import_rejected_clean(&database, &dir, &corrupt);

    let bad_json = dir.join("bad-json.zip");
    write_zip(
        &bad_json,
        &[("manifest.json".into(), b"{not-json".to_vec())],
    );
    assert_import_rejected_clean(&database, &dir, &bad_json);

    let bad_ver = dir.join("bad-ver.zip");
    write_zip(
        &bad_ver,
        &[(
            "manifest.json".into(),
            br#"{"formatVersion":99,"exportedAt":1,"board":{"id":"x","title":"x","createdAt":1,"updatedAt":1,"archived":false},"nodes":[],"edges":[],"groups":[],"media":[]}"#.to_vec(),
        )],
    );
    assert_import_rejected_clean(&database, &dir, &bad_ver);

    let traversal = dir.join("slip.zip");
    write_zip(
        &traversal,
        &[
            ("../escape.txt".into(), b"pwned".to_vec()),
            (
                "manifest.json".into(),
                br#"{"formatVersion":1,"exportedAt":1,"board":{"id":"x","title":"x","createdAt":1,"updatedAt":1,"archived":false},"nodes":[],"edges":[],"groups":[],"media":[]}"#.to_vec(),
            ),
        ],
    );
    assert_import_rejected_clean(&database, &dir, &traversal);
    assert!(!dir.join("..").join("escape.txt").exists());
    assert!(!dir.join("escape.txt").exists());
}

// --- P027：可灵官方生成通道 ------------------------------------------------

const KLING_AK: &str = "kling-ak-fixture-not-real";
const KLING_SK: &str = "kling-sk-fixture-not-real";

fn kling_test_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|poison| poison.into_inner())
}

struct KlingEnvGuard;

impl Drop for KlingEnvGuard {
    fn drop(&mut self) {
        std::env::remove_var("STAR_CANVAS_KLING_BASE_URL");
        std::env::remove_var("STAR_CANVAS_KLING_POLL_MS");
        std::env::remove_var("STAR_CANVAS_KLING_TIMEOUT_MS");
        std::env::remove_var("STAR_CANVAS_KLING_IMAGE_MODEL");
        std::env::remove_var("STAR_CANVAS_KLING_VIDEO_MODEL");
        std::env::remove_var("STAR_CANVAS_KLING_VIDEO_MODE");
    }
}

#[derive(Clone, Copy)]
enum MockKlingMode {
    ImageOk,
    ImageHtml,
    ImageFailed,
    VideoTextOk,
    VideoImageOk,
    VideoHold,
    VideoResume,
}

struct MockKling {
    base: String,
    last_create_path: std::sync::Arc<std::sync::Mutex<String>>,
    last_create_body: std::sync::Arc<std::sync::Mutex<String>>,
    last_auth: std::sync::Arc<std::sync::Mutex<String>>,
    create_count: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    poll_count: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    cdn_had_auth: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

fn http_header(req: &str, name: &str) -> Option<String> {
    let needle = format!("{}:", name.to_ascii_lowercase());
    for line in req.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix(&needle) {
            let raw = &line[line.len() - rest.len()..];
            return Some(raw.trim().to_string());
        }
    }
    None
}

fn spawn_kling(mode: MockKlingMode) -> MockKling {
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let last_create_path = Arc::new(Mutex::new(String::new()));
    let last_create_body = Arc::new(Mutex::new(String::new()));
    let last_auth = Arc::new(Mutex::new(String::new()));
    let create_count = Arc::new(AtomicUsize::new(0));
    let poll_count = Arc::new(AtomicUsize::new(0));
    let cdn_had_auth = Arc::new(AtomicBool::new(false));
    let path_bg = last_create_path.clone();
    let body_bg = last_create_body.clone();
    let auth_bg = last_auth.clone();
    let create_bg = create_count.clone();
    let poll_bg = poll_count.clone();
    let cdn_bg = cdn_had_auth.clone();
    let base = format!("http://127.0.0.1:{port}");
    let base_bg = base.clone();

    std::thread::spawn(move || {
        for incoming in listener.incoming() {
            let Ok(mut sock) = incoming else { continue };
            let req = read_http(&mut sock);
            let path = http_path(&req);
            let method = req
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().next())
                .unwrap_or("GET");
            if let Some(auth) = http_header(&req, "Authorization") {
                *auth_bg.lock().unwrap() = auth;
            }

            if path.starts_with("/cdn/") {
                if http_header(&req, "Authorization").is_some() {
                    cdn_bg.store(true, Ordering::SeqCst);
                }
                if path.contains("bad") || matches!(mode, MockKlingMode::ImageHtml) {
                    write_http_text(
                        &mut sock,
                        200,
                        "<html><body>not an image kling-ak-fixture-not-real</body></html>",
                    );
                } else if path.ends_with(".mp4") {
                    write_http_bytes(&mut sock, 200, &sample_mp4());
                } else {
                    write_http_bytes(&mut sock, 200, &sample_png_pixels(16, 12));
                }
                continue;
            }

            if method == "POST"
                && (path == "/v1/images/generations"
                    || path == "/v1/videos/text2video"
                    || path == "/v1/videos/image2video")
            {
                create_bg.fetch_add(1, Ordering::SeqCst);
                *path_bg.lock().unwrap() = path.clone();
                *body_bg.lock().unwrap() = http_body(&req).to_string();
                write_http_text(
                    &mut sock,
                    200,
                    r#"{"code":0,"message":"SUCCEED","data":{"task_id":"kling-task-p027","task_status":"submitted"}}"#,
                );
                continue;
            }

            if method == "GET"
                && (path.starts_with("/v1/images/generations/")
                    || path.starts_with("/v1/videos/text2video/")
                    || path.starts_with("/v1/videos/image2video/"))
            {
                let n = poll_bg.fetch_add(1, Ordering::SeqCst);
                let payload = match mode {
                    MockKlingMode::ImageFailed => format!(
                        r#"{{"code":0,"data":{{"task_id":"kling-task-p027","task_status":"failed","task_status_msg":"mock image failed {KLING_AK} {KLING_SK}"}}}}"#
                    ),
                    MockKlingMode::VideoHold => {
                        r#"{"code":0,"data":{"task_id":"kling-task-p027","task_status":"processing"}}"#
                            .to_string()
                    }
                    MockKlingMode::VideoResume => format!(
                        r#"{{"code":0,"data":{{"task_id":"kling-task-p027","task_status":"succeed","task_result":{{"videos":[{{"url":"{base_bg}/cdn/out.mp4","duration":"10"}}]}}}}}}"#
                    ),
                    MockKlingMode::VideoTextOk | MockKlingMode::VideoImageOk => {
                        if n == 0 {
                            r#"{"code":0,"data":{"task_id":"kling-task-p027","task_status":"submitted"}}"#
                                .to_string()
                        } else if n == 1 {
                            r#"{"code":0,"data":{"task_id":"kling-task-p027","task_status":"processing"}}"#
                                .to_string()
                        } else {
                            format!(
                                r#"{{"code":0,"data":{{"task_id":"kling-task-p027","task_status":"succeed","task_result":{{"videos":[{{"url":"{base_bg}/cdn/out.mp4","duration":"10"}}]}}}}}}"#
                            )
                        }
                    }
                    MockKlingMode::ImageOk | MockKlingMode::ImageHtml => {
                        if n == 0 {
                            r#"{"code":0,"data":{"task_id":"kling-task-p027","task_status":"submitted"}}"#
                                .to_string()
                        } else if n == 1 {
                            r#"{"code":0,"data":{"task_id":"kling-task-p027","task_status":"processing"}}"#
                                .to_string()
                        } else {
                            let body = body_bg.lock().unwrap().clone();
                            let n_images = serde_json::from_str::<serde_json::Value>(&body)
                                .ok()
                                .and_then(|v| v.get("n").and_then(|n| n.as_i64()))
                                .unwrap_or(1)
                                .clamp(1, 8);
                            let images: Vec<String> = (0..n_images)
                                .map(|i| {
                                    format!(
                                        r#"{{"url":"{base_bg}/cdn/out-{i}.png"}}"#
                                    )
                                })
                                .collect();
                            format!(
                                r#"{{"code":0,"data":{{"task_id":"kling-task-p027","task_status":"succeed","task_result":{{"images":[{}]}}}}}}"#,
                                images.join(",")
                            )
                        }
                    }
                };
                write_http_text(&mut sock, 200, &payload);
                continue;
            }

            write_http_text(&mut sock, 404, r#"{"code":404,"message":"not found"}"#);
        }
    });

    MockKling {
        base,
        last_create_path,
        last_create_body,
        last_auth,
        create_count,
        poll_count,
        cdn_had_auth,
    }
}

fn with_kling_mock<T>(mode: MockKlingMode, f: impl FnOnce(&MockKling) -> T) -> T {
    let _lock = kling_test_lock();
    let mock = spawn_kling(mode);
    std::env::set_var("STAR_CANVAS_KLING_BASE_URL", &mock.base);
    std::env::set_var("STAR_CANVAS_KLING_POLL_MS", "20");
    std::env::set_var("STAR_CANVAS_KLING_TIMEOUT_MS", "8000");
    std::env::set_var("STAR_CANVAS_KLING_IMAGE_MODEL", "kling-v2-1");
    std::env::set_var("STAR_CANVAS_KLING_VIDEO_MODEL", "kling-v2-6");
    std::env::set_var("STAR_CANVAS_KLING_VIDEO_MODE", "std");
    let _env = KlingEnvGuard;
    f(&mock)
}

fn enqueue_kling_image(
    database: &Db,
    board_id: &str,
    prompt: &str,
    refs: &[String],
    count: i64,
    ratio: &str,
) -> (String, String) {
    let enqueued = ranmiki_canvas_lib::enqueue_media_message(
        database,
        board_id,
        prompt,
        refs,
        "image",
        ratio,
        count,
        "medium",
        Some("kling"),
        None,
        None,
        None,
    )
    .unwrap();
    (
        enqueued["taskId"].as_str().unwrap().to_string(),
        enqueued["taskNodeId"].as_str().unwrap().to_string(),
    )
}

fn assert_kling_jwt(auth: &str) {
    let token = auth
        .strip_prefix("Bearer ")
        .unwrap_or_else(|| panic!("Authorization 应是 Bearer JWT: {auth}"));
    let payload = ranmiki_canvas_lib::kling::verify_jwt(token, KLING_SK).expect("JWT 应能验签");
    assert_eq!(payload["iss"], KLING_AK);
    let exp = payload["exp"].as_u64().expect("exp 应是秒");
    let nbf = payload["nbf"].as_u64().expect("nbf 应是秒");
    let now = ranmiki_canvas_lib::kling::now_unix_secs();
    assert!(exp > now, "exp 应在未来");
    assert!(nbf <= now, "nbf 应不晚于现在");
    assert!(exp - nbf >= 1800, "exp/nbf 应按 1800 秒窗口");
    assert!(exp < 10_000_000_000, "exp 必须是 Unix 秒而不是毫秒");
}

#[test]
fn kling_hs256_jwt_and_secret_redaction() {
    let digest = ranmiki_canvas_lib::kling::sha256(b"abc");
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(
        hex,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );

    let now = 1_700_000_000u64;
    let jwt = ranmiki_canvas_lib::kling::sign_jwt(KLING_AK, KLING_SK, now);
    let payload = ranmiki_canvas_lib::kling::verify_jwt(&jwt, KLING_SK).unwrap();
    assert_eq!(payload["iss"], KLING_AK);
    assert_eq!(payload["exp"], now + 1800);
    assert_eq!(payload["nbf"], now - 5);
    assert!(ranmiki_canvas_lib::kling::verify_jwt(&jwt, "wrong-secret").is_err());

    let keys = ranmiki_canvas_lib::kling::KlingKeys {
        access_key: KLING_AK.into(),
        secret_key: KLING_SK.into(),
    };
    let leaked = format!("失败 {KLING_AK} {KLING_SK} Bearer {jwt}");
    let redacted = ranmiki_canvas_lib::kling::redact_all(&keys, Some(&jwt), &leaked);
    assert!(!redacted.contains(KLING_AK), "{redacted}");
    assert!(!redacted.contains(KLING_SK), "{redacted}");
    assert!(!redacted.contains(&jwt), "{redacted}");
}

#[test]
fn kling_keys_are_sealed_and_roundtrip_without_plaintext() {
    let dir = tmp_dir("kling-seal");
    ranmiki_canvas_lib::secrets::seal_kling(&dir, KLING_AK, KLING_SK).unwrap();
    let stored = fs::read(dir.join("secrets").join("kling.bin")).unwrap();
    assert!(
        !stored.windows(KLING_AK.len()).any(|w| w == KLING_AK.as_bytes()),
        "密文文件里不能出现明文 Access Key"
    );
    assert!(
        !stored.windows(KLING_SK.len()).any(|w| w == KLING_SK.as_bytes()),
        "密文文件里不能出现明文 Secret Key"
    );
    let opened = ranmiki_canvas_lib::secrets::open_kling(&dir).unwrap().unwrap();
    assert_eq!(opened.0, KLING_AK);
    assert_eq!(opened.1, KLING_SK);
    let hint = ranmiki_canvas_lib::secrets::kling_access_hint(&dir).unwrap();
    assert!(hint.starts_with("****"));
    assert!(!hint.contains(KLING_AK));
    ranmiki_canvas_lib::secrets::clear_kling(&dir).unwrap();
    assert!(!ranmiki_canvas_lib::secrets::kling_configured(&dir));
}

#[test]
fn kling_text_to_image_polls_and_lands_nodes() {
    with_kling_mock(MockKlingMode::ImageOk, |mock| {
        let dir = tmp_dir("kling-img-ok");
        let database = Db::open(&dir).unwrap();
        ranmiki_canvas_lib::secrets::seal_kling(&dir, KLING_AK, KLING_SK).unwrap();
        let board_id = "board-kling-img";
        {
            let conn = database.lock();
            db::create_board(&conn, board_id, "可灵生图", 1).unwrap();
        }
        let (task_id, _) = enqueue_kling_image(&database, board_id, "星空裙", &[], 2, "16:9");
        ranmiki_canvas_lib::queue::run_image_task(&database, &task_id, None).unwrap();

        let body = mock.last_create_body.lock().unwrap().clone();
        let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(parsed["model_name"], "kling-v2-1");
        assert_eq!(parsed["n"], 2);
        assert_eq!(parsed["aspect_ratio"], "16:9");
        assert_eq!(parsed["resolution"], "1k");
        assert!(parsed.get("image").is_none());
        assert_eq!(mock.last_create_path.lock().unwrap().as_str(), "/v1/images/generations");
        assert_kling_jwt(&mock.last_auth.lock().unwrap());
        assert!(!mock.cdn_had_auth.load(std::sync::atomic::Ordering::SeqCst));
        assert!(mock.poll_count.load(std::sync::atomic::Ordering::SeqCst) >= 3);

        let conn = database.lock();
        let task = db::get_task(&conn, &task_id).unwrap().unwrap();
        assert_eq!(task.status, "completed");
        assert_eq!(task.provider.as_deref(), Some("kling"));
        assert_eq!(task.external_kind.as_deref(), Some("kling_image"));
        assert_eq!(task.external_task_id.as_deref(), Some("kling-task-p027"));
        drop(conn);
        let nodes = result_nodes(&database, board_id, &task_id);
        assert_eq!(nodes.len(), 2);
        for node in nodes {
            let key = node.image_blob_key.clone().unwrap();
            let bytes = fs::read(database.data_dir.join("media").join(&key)).unwrap();
            assert!(ranmiki_canvas_lib::kling::looks_like_image(&bytes));
            assert!(node.thumb_blob_key.is_some(), "生图结果要有缩略图");
        }
    });
}

#[test]
fn kling_ref_image_sends_raw_base64_without_data_prefix() {
    with_kling_mock(MockKlingMode::ImageOk, |mock| {
        let dir = tmp_dir("kling-img-ref");
        let database = Db::open(&dir).unwrap();
        ranmiki_canvas_lib::secrets::seal_kling(&dir, KLING_AK, KLING_SK).unwrap();
        let board_id = "board-kling-ref";
        {
            let conn = database.lock();
            db::create_board(&conn, board_id, "参考生图", 1).unwrap();
            db::upsert_node(&conn, &sample_node(board_id, "ref-s1", "参考S1")).unwrap();
        }
        write_ref_png(&database, board_id, "ref-s1");
        let (task_id, _) =
            enqueue_kling_image(&database, board_id, "按图1重画", &["ref-s1".into()], 1, "1:1");
        ranmiki_canvas_lib::queue::run_image_task(&database, &task_id, None).unwrap();

        let body = mock.last_create_body.lock().unwrap().clone();
        let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
        let image = parsed["image"].as_str().expect("参考图应写入 image");
        assert!(
            !image.starts_with("data:"),
            "可灵参考图必须是裸 Base64，不能带 data: 前缀: {image}"
        );
        assert!(image.len() > 20);
        let conn = database.lock();
        let task = db::get_task(&conn, &task_id).unwrap().unwrap();
        assert_eq!(task.status, "completed");
    });
}

#[test]
fn kling_image_html_download_rolls_back() {
    with_kling_mock(MockKlingMode::ImageHtml, |_mock| {
        let dir = tmp_dir("kling-img-html");
        let database = Db::open(&dir).unwrap();
        ranmiki_canvas_lib::secrets::seal_kling(&dir, KLING_AK, KLING_SK).unwrap();
        let board_id = "board-kling-html";
        {
            let conn = database.lock();
            db::create_board(&conn, board_id, "假图", 1).unwrap();
        }
        let (task_id, task_node_id) =
            enqueue_kling_image(&database, board_id, "下载到网页", &[], 1, "1:1");
        ranmiki_canvas_lib::queue::run_image_task(&database, &task_id, None).unwrap();
        let conn = database.lock();
        let task = db::get_task(&conn, &task_id).unwrap().unwrap();
        assert_eq!(task.status, "failed");
        let err = task.error.clone().unwrap_or_default();
        assert!(!err.contains(KLING_AK) && !err.contains(KLING_SK), "{err}");
        drop(conn);
        assert!(result_nodes(&database, board_id, &task_id).is_empty());
        let leftovers: Vec<_> = media_files_for_board(&database, board_id)
            .into_iter()
            .filter(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("gen-")
            })
            .collect();
        assert!(leftovers.is_empty(), "失败后不能留下结果媒体: {leftovers:?}");
        let conn = database.lock();
        let data = db::get_board_data(&conn, board_id).unwrap();
        assert_eq!(data.nodes.len(), 1);
        assert_eq!(data.nodes[0].id, task_node_id);
    });
}

#[test]
fn kling_image_failed_redacts_keys() {
    with_kling_mock(MockKlingMode::ImageFailed, |_mock| {
        let dir = tmp_dir("kling-img-fail");
        let database = Db::open(&dir).unwrap();
        ranmiki_canvas_lib::secrets::seal_kling(&dir, KLING_AK, KLING_SK).unwrap();
        let board_id = "board-kling-fail";
        {
            let conn = database.lock();
            db::create_board(&conn, board_id, "失败", 1).unwrap();
        }
        let (task_id, _) = enqueue_kling_image(&database, board_id, "会失败", &[], 1, "1:1");
        ranmiki_canvas_lib::queue::run_image_task(&database, &task_id, None).unwrap();
        let conn = database.lock();
        let task = db::get_task(&conn, &task_id).unwrap().unwrap();
        assert_eq!(task.status, "failed");
        let err = task.error.clone().unwrap_or_default();
        assert!(!err.contains(KLING_AK) && !err.contains(KLING_SK), "{err}");
        assert!(err.contains("mock image failed"), "{err}");
    });
}

#[test]
fn kling_text2video_lands_video_node() {
    with_kling_mock(MockKlingMode::VideoTextOk, |mock| {
        let dir = tmp_dir("kling-t2v");
        let database = Db::open(&dir).unwrap();
        ranmiki_canvas_lib::secrets::seal_kling(&dir, KLING_AK, KLING_SK).unwrap();
        let board_id = "board-kling-t2v";
        {
            let conn = database.lock();
            db::create_board(&conn, board_id, "文生视频", 1).unwrap();
        }
        let (task_id, _) = enqueue_video(
            &database,
            board_id,
            "星空裙转身",
            &[],
            "9:16",
            "medium",
            Some("kling"),
        );
        ranmiki_canvas_lib::queue::run_image_task(&database, &task_id, None).unwrap();

        assert_eq!(
            mock.last_create_path.lock().unwrap().as_str(),
            "/v1/videos/text2video"
        );
        let parsed: serde_json::Value =
            serde_json::from_str(&mock.last_create_body.lock().unwrap()).unwrap();
        assert_eq!(parsed["model_name"], "kling-v2-6");
        assert_eq!(parsed["duration"], "10");
        assert_eq!(parsed["mode"], "std");
        assert_eq!(parsed["aspect_ratio"], "9:16");
        assert_kling_jwt(&mock.last_auth.lock().unwrap());
        assert!(!mock.cdn_had_auth.load(std::sync::atomic::Ordering::SeqCst));

        let conn = database.lock();
        let task = db::get_task(&conn, &task_id).unwrap().unwrap();
        assert_eq!(task.status, "completed");
        assert_eq!(task.provider.as_deref(), Some("kling"));
        assert_eq!(task.external_kind.as_deref(), Some("kling_text2video"));
        drop(conn);
        let nodes = video_result_nodes(&database, board_id, &task_id);
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].kind, "video");
        let key = nodes[0].image_blob_key.clone().unwrap();
        assert!(key.ends_with(".mp4"), "{key}");
        let bytes = fs::read(database.data_dir.join("media").join(&key)).unwrap();
        assert!(ranmiki_canvas_lib::seedance::looks_like_video(&bytes));
    });
}

#[test]
fn kling_image2video_sends_raw_base64_image_and_tail() {
    with_kling_mock(MockKlingMode::VideoImageOk, |mock| {
        let dir = tmp_dir("kling-i2v");
        let database = Db::open(&dir).unwrap();
        ranmiki_canvas_lib::secrets::seal_kling(&dir, KLING_AK, KLING_SK).unwrap();
        let board_id = "board-kling-i2v";
        {
            let conn = database.lock();
            db::create_board(&conn, board_id, "图生视频", 1).unwrap();
            db::upsert_node(&conn, &sample_node(board_id, "ref-a", "图A")).unwrap();
            db::upsert_node(&conn, &sample_node(board_id, "ref-b", "图B")).unwrap();
        }
        let dir_media = database.data_dir.join("media").join(board_id);
        fs::create_dir_all(&dir_media).unwrap();
        fs::write(dir_media.join("ref-a.png"), sample_png_pixels(32, 24)).unwrap();
        fs::write(dir_media.join("ref-b.png"), sample_png_pixels(20, 28)).unwrap();

        let (task_id, _) = enqueue_video(
            &database,
            board_id,
            "图1走到图2",
            &["ref-a".into(), "ref-b".into()],
            "16:9",
            "short",
            Some("kling"),
        );
        ranmiki_canvas_lib::queue::run_image_task(&database, &task_id, None).unwrap();

        assert_eq!(
            mock.last_create_path.lock().unwrap().as_str(),
            "/v1/videos/image2video"
        );
        let parsed: serde_json::Value =
            serde_json::from_str(&mock.last_create_body.lock().unwrap()).unwrap();
        let image = parsed["image"].as_str().unwrap();
        let tail = parsed["image_tail"].as_str().unwrap();
        assert!(!image.starts_with("data:"), "{image}");
        assert!(!tail.starts_with("data:"), "{tail}");
        assert_ne!(image, tail);
        assert_eq!(parsed["duration"], "5");
        let conn = database.lock();
        let task = db::get_task(&conn, &task_id).unwrap().unwrap();
        assert_eq!(task.status, "completed");
        assert_eq!(task.external_kind.as_deref(), Some("kling_image2video"));
    });
}

#[test]
fn kling_cancel_during_polling_writes_nothing() {
    with_kling_mock(MockKlingMode::VideoHold, |_mock| {
        let dir = tmp_dir("kling-cancel");
        let database = Db::open(&dir).unwrap();
        ranmiki_canvas_lib::secrets::seal_kling(&dir, KLING_AK, KLING_SK).unwrap();
        let board_id = "board-kling-cancel";
        {
            let conn = database.lock();
            db::create_board(&conn, board_id, "取消", 1).unwrap();
        }
        let (task_id, _) = enqueue_video(
            &database,
            board_id,
            "取消轮询",
            &[],
            "16:9",
            "medium",
            Some("kling"),
        );
        let db_bg = database.clone();
        let task_bg = task_id.clone();
        let handle = std::thread::spawn(move || {
            ranmiki_canvas_lib::queue::run_image_task(&db_bg, &task_bg, None)
        });

        let started = std::time::Instant::now();
        loop {
            let status = {
                let conn = database.lock();
                db::get_task(&conn, &task_id)
                    .unwrap()
                    .map(|task| task.status)
                    .unwrap_or_default()
            };
            if status == "generating" || started.elapsed() > std::time::Duration::from_secs(3) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        {
            let conn = database.lock();
            let mut task = db::get_task(&conn, &task_id).unwrap().unwrap();
            task.status = "cancelled".into();
            db::upsert_task(&conn, &task).unwrap();
        }
        handle.join().unwrap().unwrap();

        let conn = database.lock();
        let task = db::get_task(&conn, &task_id).unwrap().unwrap();
        assert_eq!(task.status, "cancelled");
        assert!(task.result_node_ids.is_empty());
        drop(conn);
        assert!(video_result_nodes(&database, board_id, &task_id).is_empty());
    });
}

#[test]
fn kling_restart_resumes_existing_remote_task_without_recreate() {
    with_kling_mock(MockKlingMode::VideoResume, |mock| {
        let dir = tmp_dir("kling-resume");
        let database = Db::open(&dir).unwrap();
        ranmiki_canvas_lib::secrets::seal_kling(&dir, KLING_AK, KLING_SK).unwrap();
        let board_id = "board-kling-resume";
        {
            let conn = database.lock();
            db::create_board(&conn, board_id, "续询", 1).unwrap();
        }
        let (task_id, _) = enqueue_video(
            &database,
            board_id,
            "重启后续询",
            &[],
            "16:9",
            "medium",
            Some("kling"),
        );
        {
            let conn = database.lock();
            let mut task = db::get_task(&conn, &task_id).unwrap().unwrap();
            task.status = "generating".into();
            task.external_task_id = Some("kling-task-p027".into());
            task.external_kind = Some("kling_text2video".into());
            db::upsert_task(&conn, &task).unwrap();
        }
        ranmiki_canvas_lib::queue::run_image_task(&database, &task_id, None).unwrap();

        assert_eq!(
            mock.create_count.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "重启续询不能重新创建远端任务"
        );
        assert!(mock.poll_count.load(std::sync::atomic::Ordering::SeqCst) >= 1);
        let conn = database.lock();
        let task = db::get_task(&conn, &task_id).unwrap().unwrap();
        assert_eq!(task.status, "completed");
        drop(conn);
        assert_eq!(video_result_nodes(&database, board_id, &task_id).len(), 1);
    });
}

#[test]
fn kling_downloaded_bytes_must_look_like_image_or_video() {
    assert!(!ranmiki_canvas_lib::kling::looks_like_image(b""));
    assert!(!ranmiki_canvas_lib::kling::looks_like_image(
        b"<html><body>403 Forbidden</body></html>"
    ));
    assert!(ranmiki_canvas_lib::kling::looks_like_image(&sample_png_pixels(8, 8)));
}

