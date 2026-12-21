// DbOriginalView 数据源配置：分类/网格列/各类型差异 CONFIG（原 DbOriginalView.vue 内联拆出）。
// 工厂在 setup 时调用，$t 求值时机不变。
import { t as $t } from '../../locales/index.js'

export function buildDbConfig() {
  const C = (label,icon,color)=>({label,icon,color})
  const CAT = {
    table:C($t('表'),'mdi-table','#3E9B8F'), view:C($t('视图'),'mdi-view-dashboard-outline','#7C5CD6'),
    matview:C($t('物化视图'),'mdi-table-large','#0E9BB5'), seq:C($t('序列'),'mdi-pound','#2E9E5B'),
    routine:C($t('存储过程/函数'),'mdi-function-variant','#D9930D'), func:C($t('函数'),'mdi-function-variant','#D9930D'),
    query:C($t('查询'),'mdi-console-line','#3671E8'), er:C($t('ER 图'),'mdi-relation-many-to-many','#3671E8'),
    coll:C($t('集合'),'mdi-table','#3E9B8F'), index:C($t('索引'),'mdi-table','#3E9B8F'),
  }
  const COLS = {
    pg:[['name',$t('名称')],['rows',$t('预估行数')],['comment',$t('注释')],['owner',$t('所有者')],['tablespace',$t('表空间')]],
    ss:[['name',$t('名称')],['rows',$t('预估行数')],['comment',$t('注释')],['owner',$t('所有者')],['created',$t('创建时间')]],
    lite:[['name',$t('名称')],['pk',$t('主键')],['fields',$t('字段')],['indexes',$t('索引')],['fks',$t('外键')]],
    cassandra:[['name',$t('名称')],['pk',$t('主键（分区+聚簇）')],['fields',$t('字段数')],['comment',$t('注释')]],
    ch:[['name',$t('名称')],['comment',$t('注释')],['engine',$t('引擎')],['fields',$t('字段')],['pk',$t('主键')],['sortKey',$t('排序键')],['partitionKey',$t('分区键')],['storagePolicy',$t('储存策略')],['temp',$t('临时表')],['rows',$t('行')],['data',$t('数据长度')]],
    doris:[['name',$t('名称')],['comment',$t('注释')],['rows',$t('预估行数')],['data',$t('数据长度')],['index',$t('索引长度')],['autoInc',$t('自增')],['engine',$t('引擎')],['charset',$t('编码')],['updated',$t('更新时间')],['created',$t('创建时间')]],
    td:[['name',$t('名称')],['comment',$t('注释')],['type',$t('类型')],['engine',$t('引擎')],['fields',$t('字段')]],
    mongo:[['name',$t('集合')],['type',$t('类型')],['estDocs',$t('估算文档')],['dataSize',$t('数据大小')],['indexSize',$t('索引大小')],['sampleFields',$t('采样字段')],['indexCount',$t('索引')],['comment',$t('注释')]],
    es:[['name',$t('索引')],['docCount',$t('文档数（含嵌套）')],['storeSize',$t('存储大小（含副本）')],['priSize',$t('主分片大小')],['fieldCount',$t('字段数')]],
    saved:[['name',$t('名称')],['stmt',$t('语句')],['updated',$t('更新时间')],['created',$t('创建时间')]],
  }
  const CONFIG = {
    PostgreSQL:{ cats:[CAT.table,CAT.view,CAT.matview,CAT.seq,CAT.routine,CAT.query,CAT.er], cols:COLS.pg, schemaLevel:true,
      designerKind:'postgres', ddlLabel:'DDL', commitBar:true, objLabel:$t('表'), mockDbs:['user_db','order_db','postgres'], mockSchemas:['public','app','audit'] },
    SQLServer:{ cats:[CAT.table,CAT.view,CAT.seq,CAT.routine,CAT.query,CAT.er], cols:COLS.ss, schemaLevel:true,
      designerKind:'sql_server', ddlLabel:'DDL', commitBar:true, objLabel:$t('表'), mockDbs:['erp_db','master','report_db'], mockSchemas:['dbo','sales','audit'] },
    SQLite:{ cats:[CAT.table,CAT.view,CAT.query,CAT.er], cols:COLS.lite,
      designerKind:'sqlite', ddlLabel:'DDL', commitBar:true, objLabel:$t('表'), mockDbs:['main','attached_db'] },
    DuckDB:{ cats:[CAT.table,CAT.func,CAT.seq,CAT.view,CAT.query,CAT.er], cols:COLS.lite, schemaLevel:true,
      designerKind:'duckdb', ddlLabel:'DDL', commitBar:true, objLabel:$t('表'), mockDbs:['analytics','memory'], mockSchemas:['main','staging'] },
    ClickHouse:{ cats:[CAT.table,CAT.view,CAT.query,CAT.er], cols:COLS.ch,
      designerKind:'clickhouse', ddlLabel:'DDL', commitBar:true, objLabel:$t('表'), mockDbs:['report_db','default','system'] },
    Doris:{ cats:[CAT.table,CAT.view,CAT.matview,CAT.query,CAT.er,CAT.routine], cols:COLS.doris,
      designerKind:'doris', ddlLabel:'DDL', commitBar:true, objLabel:$t('表'), mockDbs:['warehouse','ods','dwd'] },
    StarRocks:{ cats:[CAT.table,CAT.view,CAT.matview,CAT.query,CAT.er,CAT.routine], cols:COLS.doris,
      designerKind:'starrocks', ddlLabel:'DDL', commitBar:true, objLabel:$t('表'), mockDbs:['warehouse','ods','dwd'] },
    TDengine:{ cats:[CAT.table,CAT.query,CAT.er], cols:COLS.td,
      designerKind:'tdengine', ddlLabel:'DDL', commitBar:true, objLabel:$t('表'), mockDbs:['iot_db','power','log'] },
    Cassandra:{ cats:[CAT.table,CAT.view,CAT.query,CAT.er,CAT.routine], cols:COLS.cassandra,
      designerKind:'cassandra', ddlLabel:'DDL', commitBar:true, objLabel:$t('表'), mockDbs:['wide_db','app_keyspace'] },
    MongoDB:{ cats:[CAT.coll,CAT.query], cols:COLS.mongo, queryKind:'mongo',
      designerKind:'mongo', ddlLabel:'DDL', commitBar:false, objLabel:$t('集合'), docPane:'BSON', docEmpty:$t('选择一行'), mockDbs:['shop','analytics','logs'] },
    Elasticsearch:{ cats:[CAT.index,CAT.query], cols:COLS.es, queryKind:'es', topCats:true,
      designerKind:'elasticsearch', ddlLabel:'Mapping', commitBar:false, objLabel:$t('索引'), docPane:'JSON _source', docEmpty:$t('选择一行以查看或编辑文档'), mockDbs:[] },
  }
  return { CAT, COLS, CONFIG }
}
