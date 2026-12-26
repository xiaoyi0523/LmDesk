// 连接库初始化状态分类（纯逻辑，无 Vue 依赖，可直接 node --test）。
// 连接列表与连接库状态同时失败时必须区分三种情况：
// - create：状态查询成功且库不存在 -> 首次创建流程
// - unlock：状态查询成功且库已存在 -> 输入主密码解锁
// - error：状态查询本身失败 -> 读取失败错误态（可重试），
//   绝不能当成「未创建」进创建库流程，否则会误导用户用新密码
//   覆盖已有连接库。
// listOk（列表读取成功）恒为 ready，与状态查询结果无关。
export function classifyVaultState({ listOk, statusOk, exists } = {}) {
  if (listOk) return 'ready'
  if (!statusOk) return 'error'
  return exists ? 'unlock' : 'create'
}
