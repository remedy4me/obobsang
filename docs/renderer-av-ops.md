# 原版编辑器的数据库操作

本模块供桌面版 Protyle 使用，沿用原版表格、画廊和看板的操作与响应。写入当前工作空间的数据库资源副本，保留原始导入快照。事务按数据库版本校验，任一操作失败时整批回滚。

## 桌面接线

- 读取 `/api/av/getAttributeViewAddingBlockDefaultValues` 和 `/api/av/getAttributeViewRowSort` 时调用 `Store::api`。如果请求未指定视图，根据载体块的当前选择补齐 `viewID`。新增预览只生成临时值，拖动预览返回顺序和排序冲突信息，两者都不保存资源。
- `/api/transactions` 仍使用 `Store::renderer_av_transactions_for`。宿主校验当前文档、载体块和写权限，传入最近渲染记录的数据库版本，成功后更新版本。切换视图按载体块记录，避免多个嵌入彼此覆盖。
- 原版的独立写接口 `/api/av/setAttrViewGroup` 可在同一权限和版本检查下转为以下事务。取原请求的 `avID`、`blockID` 和 `group`，按上述规则补齐视图。成功后使用 `renderer_av_render` 返回对应视图的原版响应，沿用原请求的 `ignoreRows`。取消分组要求显式传入空规则，不能把缺失的参数当成删除。

```js
const request = {
    reqId: 1,
    transactions: [{doOperations: [{
        action: "setAttrViewGroup", avID, blockID, viewID, data: group
    }]}]
}
```

## 行为与边界

- 文本字段接受原版纯文字 Kramdown 和段落、文档两组 IAL。独立行的主键接受原版一个纯文本段落加尾部空段的 `richBlockDOM`。先检查段落、内容、ID，再保存规范化 Kramdown。读取时从可信文本和 ID 重建转义后的 DOM。撤销回普通标题会清掉对应富文本。拒绝绑定块改名、伪造绑定、复杂格式或内容不符的输入。
- 支持字段和视图的说明及 Unicode 图标、表列对齐、视图重排、页大小、名称与图标显隐、换行、画廊和看板的卡片尺寸、布局及封面设置。各层单独修改，保留无关视图和扩展字段。选项整表提交允许新增、重排和修改说明，拒绝可能影响其他数据库引用的删除、改名或改色。
- 从实际单选、多选值计算分组，支持原始值分组、切换组序、折叠、隐藏、取消分组、组内新增和跨组移动。新增预览和落盘共用初值规则，显式目标组优先于筛选器默认值。空组写为空选项。筛选器要求非空时会参考匹配行，可能与原版按邻近行取值不同。
- 拖动使用整份顺序快照，包含分页外和被筛选隐藏的行。核对成员和版本后才会写入。与排序冲突时需原版确认，移除排序和移动在同一事务中完成，支持原版返回的撤销快照。快照上限为 512 KiB。拒绝不完整顺序、损坏的分组缓存、不支持的排序及有排序的跨组移动。
- 此批未开放视图增删复制、日历操作、计算分组、自定义图标路径或任意富文本。自动化和子项等未支持的组合需由原版处理。

## 验证

从仓库根目录执行。互操作脚本需要相邻的 `siyuanVIP/app` 和 `.siyuan-dev/SiYuan-Kernel`，在临时工作空间通过本机回环对照响应，结束后清理。无需 GUI。

```sh
cargo test --offline --locked --no-default-features --test api_av --test av_visual --test av_groups --test av_row_flow --test av_options
cargo clippy --offline --locked --no-default-features --lib --example renderer_av_ops --test api_av -- -D warnings
cargo build --offline --locked --no-default-features --example renderer_av_ops --example renderer_av_write
python3 -B tests/renderer_av_ops_native.py
python3 -B tests/renderer_av_write_native.py
```

使用 SiYuan 3.9.0-beta.11 核验。操作脚本在表格、画廊和看板分别比较 20、30、30 次操作及渲染，写入脚本另覆盖 20 次事务。两套测试合计让原版内核重新打开 6 份 Rust 导出结果。动态时间与新生成的 ID 按对应关系比较，既有主键和选项关联保持不变。
