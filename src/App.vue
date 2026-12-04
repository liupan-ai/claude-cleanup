<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import type { CheckItemMeta, CheckResult, CleanResult } from "./types";

// 骨架列表（启动即渲染）与逐项结果
const metas = ref<CheckItemMeta[]>([]);
const results = ref<Record<string, CheckResult>>({});
const cleanResults = ref<CleanResult[]>([]);
const checking = ref(false);
const cleaning = ref(false);
const currentId = ref<string | null>(null);
const showConfirm = ref(false);
const errorMsg = ref("");
const openError = ref("");
const flashDone = ref(false);
// 用户勾选的待清理项 id
const selected = ref<Set<string>>(new Set());
// 折叠的 Section 与状态过滤
const collapsed = ref<Set<string>>(new Set());
const statusFilter = ref<string | null>(null);

const SECTION_ORDER = [
  "前置",
  "本机清理",
  "身份凭据",
  "终端浏览器",
  "浏览器数据",
  "WSL",
  "系统网络残留",
  "环境变量",
];

const sections = computed(() =>
  SECTION_ORDER.map((name) => ({
    name,
    items: metas.value.filter((m) => m.section === name),
  })).filter((s) => s.items.length > 0)
);

function resultOf(id: string): CheckResult | undefined {
  return results.value[id];
}

function countOf(status: string) {
  return Object.values(results.value).filter((r) => r.status === status).length;
}

function sectionWarnCount(name: string) {
  return metas.value.filter(
    (m) => m.section === name && results.value[m.id]?.status === "WARN"
  ).length;
}

// 状态过滤：选中过滤时只显示有对应结果的项
function visibleItems(items: CheckItemMeta[]): CheckItemMeta[] {
  if (!statusFilter.value) return items;
  return items.filter((m) => results.value[m.id]?.status === statusFilter.value);
}

function toggleFilter(status: string) {
  statusFilter.value = statusFilter.value === status ? null : status;
}

function toggleSection(name: string) {
  const next = new Set(collapsed.value);
  if (next.has(name)) {
    next.delete(name);
  } else {
    next.add(name);
  }
  collapsed.value = next;
}

const doneCount = computed(() => Object.keys(results.value).length);
const totalCount = computed(() => metas.value.length);

const selectedItems = computed(() =>
  metas.value
    .filter((m) => selected.value.has(m.id))
    .map((m) => results.value[m.id])
    .filter((r): r is CheckResult => !!r)
);

const isAdmin = computed(() => {
  const adminCheck = results.value["pre.admin"];
  return adminCheck?.detail.startsWith("以管理员运行") ?? false;
});

const canClean = computed(
  () => !checking.value && !cleaning.value && selected.value.size > 0
);

/** 文件系统路径（盘符或 UNC 开头）才提供"打开路径"按钮 */
function isOpenable(path?: string | null): boolean {
  return !!path && /^([a-zA-Z]:[\\/]|\\\\)/.test(path);
}

function toggle(item: CheckItemMeta) {
  const r = results.value[item.id];
  if (!r?.cleanable) return;
  const next = new Set(selected.value);
  if (next.has(item.id)) {
    next.delete(item.id);
  } else {
    next.add(item.id);
  }
  selected.value = next;
}

async function loadSkeleton() {
  try {
    metas.value = await invoke<CheckItemMeta[]>("list_check_items");
  } catch (e) {
    errorMsg.value = `加载检查项清单失败：${e}`;
  }
}

/** 逐项检测：高亮当前项，完成一项更新一项 */
async function doCheck() {
  if (checking.value || cleaning.value) return;
  checking.value = true;
  errorMsg.value = "";
  openError.value = "";
  cleanResults.value = [];
  results.value = {};
  selected.value = new Set();
  for (const meta of metas.value) {
    currentId.value = meta.id;
    try {
      const r = await invoke<CheckResult>("run_check", { id: meta.id });
      if (r) results.value = { ...results.value, [meta.id]: r };
    } catch (e) {
      results.value = {
        ...results.value,
        [meta.id]: {
          id: meta.id,
          section: meta.section,
          item: meta.item,
          status: "SKIP",
          detail: `检测执行失败：${e}`,
          cleanable: false,
          path: meta.path,
        },
      };
    }
  }
  currentId.value = null;
  checking.value = false;
  // 默认勾选所有可清理且状态为 WARN 的项
  selected.value = new Set(
    Object.values(results.value)
      .filter((r) => r.cleanable && r.status === "WARN")
      .map((r) => r.id)
  );
  // 短暂的成功反馈
  flashDone.value = true;
  setTimeout(() => (flashDone.value = false), 2500);
}

function askClean() {
  if (!canClean.value) return;
  showConfirm.value = true;
}

async function doClean() {
  showConfirm.value = false;
  cleaning.value = true;
  errorMsg.value = "";
  try {
    const ids = [...selected.value];
    cleanResults.value = await invoke<CleanResult[]>("run_cleanup", { ids });
  } catch (e) {
    errorMsg.value = `清理失败：${e}`;
  } finally {
    cleaning.value = false;
    // 清理完成后自动重新检测（保持逐项动画体验）
    await doCheck();
  }
}

async function openPath(path: string) {
  openError.value = "";
  try {
    await invoke("open_path", { path });
  } catch (e) {
    openError.value = String(e);
  }
}

onMounted(loadSkeleton);

// 脚本无法判定、需人工核对的项目（照抄脚本末尾清单）
const manualChecklist = [
  "Chrome 扩展存储（claude.ai 的 site data 已由本工具自动检测，扩展存储仍需人工核对）",
  "WAM 工作/学校账户、提供方侧 OAuth 授权（Notion / Sentry / Microsoft365 / Slack）是否已撤销",
  "手机端 buddy / BLE 配对记录、旧共享 deep 链接是否还留着",
  "IP 隐私标记（vpn / proxy / hosting / relay）、DNS 泄漏、IPv6 / WebRTC 泄漏、时钟同步",
  "Mihomo 配置是否已重写（旧 DIRECT 例外与旧节点已删）、自动时区与定位服务是否已关",
  "新卡账单姓名/地址、2FA 与恢复邮箱、年龄验证证件是否与旧号无重叠",
];
</script>

<template>
  <div>
    <header class="topbar">
      <h1>🧹 Claude 清理助手</h1>
      <span v-if="checking" class="progress-text">检测中 {{ doneCount }}/{{ totalCount }}</span>
      <span v-else-if="flashDone" class="progress-text done">✓ 检测完成</span>
      <span v-if="doneCount > 0" class="badge" :class="{ admin: isAdmin }">
        {{ isAdmin ? "管理员" : "普通用户" }}
      </span>
      <button class="btn primary btn-lg" :disabled="checking || cleaning" @click="doCheck">
        <span v-if="checking" class="spinner" />{{ checking ? "检测中…" : "▶ 开始检测" }}
      </button>
      <button
        class="btn danger btn-lg"
        :disabled="!canClean"
        :title="canClean ? '' : '请先检测并勾选要清理的项'"
        @click="askClean"
      >
        🧹 清理选中项<span class="count-badge">{{ selected.size }}</span>
      </button>
    </header>

    <main class="container">
      <p v-if="errorMsg" style="color: var(--danger)">{{ errorMsg }}</p>
      <p v-if="openError" style="color: var(--danger)">{{ openError }}</p>

      <div v-if="cleanResults.length" class="clean-results">
        <h3>清理结果</h3>
        <div
          v-for="c in cleanResults"
          :key="c.id"
          class="clean-line"
          :class="c.success ? 'success' : 'fail'"
        >
          {{ c.success ? "✓" : "✗" }} {{ c.item }}：{{ c.message }}
        </div>
      </div>

      <div v-if="doneCount > 0" class="summary">
        <span
          v-for="s in ['OK', 'WARN', 'INFO', 'SKIP']"
          :key="s"
          class="pill"
          :class="[s.toLowerCase(), { active: statusFilter === s }]"
          :title="statusFilter === s ? '点击取消过滤' : `点击只显示 ${s} 项`"
          @click="toggleFilter(s)"
        >
          {{ s }} {{ countOf(s) }}
        </span>
        <span v-if="statusFilter" class="filter-hint" @click="statusFilter = null">
          已过滤：{{ statusFilter }} ✕
        </span>
      </div>

      <div v-for="sec in sections" :key="sec.name" class="section">
        <h2 class="section-title" @click="toggleSection(sec.name)">
          <span class="collapse-arrow" :class="{ collapsed: collapsed.has(sec.name) }">▾</span>
          {{ sec.name }}
          <span v-if="collapsed.has(sec.name) && sectionWarnCount(sec.name)" class="warn-badge">
            {{ sectionWarnCount(sec.name) }} WARN
          </span>
        </h2>
        <template v-if="!collapsed.has(sec.name)">
          <div
            v-for="item in visibleItems(sec.items)"
            :key="item.id"
            class="check-item"
            :class="{
              selected: selected.has(item.id),
              checking: currentId === item.id,
              pending: !resultOf(item.id),
            }"
          >
            <input
              type="checkbox"
              class="item-checkbox"
              :checked="selected.has(item.id)"
              :disabled="!resultOf(item.id)?.cleanable"
              :title="
                resultOf(item.id)?.cleanable
                  ? '勾选后可随「清理选中项」一并清理'
                  : '该项不支持自动清理'
              "
              @change="toggle(item)"
            />
            <!-- 状态位：待检测 / 检测中 spinner / 结果徽标 -->
            <span v-if="currentId === item.id" class="status-badge RUNNING">
              <span class="spinner dark" />
            </span>
            <span v-else-if="resultOf(item.id)" class="status-badge" :class="resultOf(item.id)!.status">
              {{ resultOf(item.id)!.status }}
            </span>
            <span v-else class="status-badge PENDING">待检测</span>

            <div class="item-body">
              <div>
                <span class="item-name">{{ item.item }}</span>
                <span
                  v-if="resultOf(item.id)?.cleanable"
                  class="tag-cleanable"
                  style="margin-left: 8px"
                >
                  可清理
                </span>
              </div>
              <transition name="fade">
                <div v-if="resultOf(item.id)?.detail" class="item-detail">
                  {{ resultOf(item.id)!.detail }}
                </div>
              </transition>
              <div v-if="item.path" class="item-path" :title="item.path">{{ item.path }}</div>
            </div>
            <button
              v-if="isOpenable(item.path)"
              class="btn-open"
              title="在资源管理器中打开"
              @click="openPath(item.path!)"
            >
              📂
            </button>
          </div>
          <div v-if="!visibleItems(sec.items).length" class="section-empty">
            该分组下无 {{ statusFilter }} 项
          </div>
        </template>
      </div>

      <footer class="manual-checklist">
        <h3>脚本无法判定的项目，需人工按清单核对：</h3>
        <ul>
          <li v-for="(line, i) in manualChecklist" :key="i">{{ line }}</li>
        </ul>
      </footer>
    </main>

    <!-- 清理确认对话框 -->
    <div v-if="showConfirm" class="modal-mask" @click.self="showConfirm = false">
      <div class="modal">
        <h2>确认清理选中项（共 {{ selectedItems.length }} 项）</h2>
        <p class="warning">将删除以下文件 / 目录 / 注册表项，操作不可撤销：</p>
        <ul>
          <li v-for="item in selectedItems" :key="item.id">
            {{ item.item }}
            <div v-if="item.path" class="li-path" :title="item.path">{{ item.path }}</div>
          </li>
        </ul>
        <div class="modal-actions">
          <button class="btn" @click="showConfirm = false">取消</button>
          <button class="btn danger" @click="doClean">确认清理</button>
        </div>
      </div>
    </div>
  </div>
</template>
