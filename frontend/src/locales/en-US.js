// English language pack shard：按模块分片合并导出（分片在 ./en-US/，由 scripts/i18n-extract.mjs 生成，勿手改）
import part01 from './en-US/part-01.js'
import part02 from './en-US/part-02.js'
import part03 from './en-US/part-03.js'
import part04 from './en-US/part-04.js'
import part05 from './en-US/part-05.js'
import part06 from './en-US/part-06.js'
import part07 from './en-US/part-07.js'
import part08 from './en-US/part-08.js'
import part13 from './en-US/part-13.js'
import part09 from './en-US/part-09.js'
import part10 from './en-US/part-10.js'
import part11 from './en-US/part-11.js'
import part14 from './en-US/part-14.js'
import part15 from './en-US/part-15.js'
import part12 from './en-US/part-12.js'
import part16 from './en-US/part-16.js'

export default { ...part01, ...part02, ...part03, ...part04, ...part05, ...part06, ...part07, ...part08, ...part13, ...part09, ...part10,
  ...part11, ...part14, ...part15, ...part12, ...part16 }
