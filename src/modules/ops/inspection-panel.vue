<script setup lang="ts">
import { storeToRefs } from "pinia";
import { computed, ref, watch } from "vue";
import { Modal as AModal, InputNumber as AInputNumber } from "ant-design-vue";
import { Bell } from "lucide-vue-next";
import { useInspection } from "../../stores/inspection";
import { mask } from "../../api/privacy";
import { names } from "../../api/client";
import { access } from "../../api/project-access";
import { useOps } from "../../stores/ops";
const hub = useOps(),
  open = ref(false);
const inspection = useInspection();
const { targets, enabled, reports, busy, ready, cpu, disk } =
  storeToRefs(inspection);
const { poll } = inspection;
const alerts = computed(
  () => Object.values(reports.value).filter((r) => r.warning).length,
);
watch(
  () => hub.project,
  () => (open.value = false),
);
</script>
<template>
  <button class="op-stroke" @click="open = true">
    <Bell />自动巡检 {{ enabled.length || ""
    }}<span class="failure" v-if="alerts">异常 {{ alerts }}</span>
  </button>
  <a-modal
    title="项目自动巡检"
    v-model:open="open"
    :footer="null"
    width="min(92vw,var(--object-drawer))"
  >
    <p>
      勾选后立即检查，每轮结束 1
      分钟后再检查。只在本次使用中生效。项目切换、资源变化或锁定会停止。SSH
      仅采集在线终端，关系库读取性能统计，Docker 每轮读取最多 256
      个容器的用量与近期事件。历史按项目加密保存最多 7 天。
    </p>
    <div class="op-line">
      CPU %
      <a-input-number
        v-model:value="cpu"
        :min="1"
        :max="100"
        @blur="cpu ||= 90"
      />
      磁盘 %
      <a-input-number
        v-model:value="disk"
        :min="1"
        :max="100"
        @blur="disk ||= 90"
      />
      <button v-if="!ready" @click="access(hub.project).catch(() => {})">
        解锁项目
      </button>
      <button v-else :disabled="busy || !enabled.length" @click="poll">
        {{ busy ? "巡检中" : "立即巡检" }}
      </button>
      <button @click="enabled = []">停止全部</button>
    </div>
    <label class="op-line" v-for="t in targets" :key="t.id"
      ><input
        type="checkbox"
        :disabled="!ready"
        v-model="enabled"
        :value="t.id"
      />{{ names[t.env] }} · {{ mask(t.name) }}<span class="spacer" /><small>{{
        reports[t.id]?.at
      }}</small
      ><span
        v-if="reports[t.id]"
        :class="reports[t.id].warning ? 'failure' : 'success'"
        >{{
          reports[t.id].warning ||
          (inspection.samples[t.id]?.unavailable
            ? "连接正常 · 性能统计不可用"
            : "正常")
        }}</span
      ></label
    >
  </a-modal>
</template>
<style scoped>
label {
  padding: var(--pad) var(--gap);
  border-bottom: 1px solid var(--line);
}
.op-line {
  flex-wrap: wrap;
}
</style>
