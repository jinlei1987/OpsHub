<script setup lang="ts">
import { ref, onBeforeUnmount, nextTick } from "vue";
import { Modal as AModal } from "ant-design-vue";
import { api } from "../../api/client";
import { scrub } from "./docker-client";
const props = defineProps<{ session: string; remote: string; name: string }>();
const emit = defineEmits<{ close: [] }>();
const offset = ref(0),
  size = ref(0),
  text = ref(""),
  term = ref(""),
  at = ref(0),
  version = ref(""),
  message = ref(""),
  busy = ref(false),
  mark = ref(-1),
  word = ref("");
let serial = 0;
const hit = ref<HTMLElement>(),
  split = ref(-1);
function stop() {
  serial++;
  busy.value = false;
}
onBeforeUnmount(stop);
async function load(pos: number, q = "") {
  if (busy.value || !Number.isSafeInteger(pos) || pos < 0) return;
  const token = ++serial;
  busy.value = true;
  message.value = "";
  try {
    do {
      const info = await api<{
        version: string;
        size: number;
        start: number;
        found?: number;
        text: string;
        next?: number;
      }>("ssh_files", {
        session: props.session,
        request: {
          action: "segment",
          remote: props.remote,
          name: props.name,
          offset: pos,
          text: q,
          version: version.value,
        },
      });
      if (serial !== token) return;
      version.value = info.version;
      size.value = info.size;
      if (info.next !== undefined) {
        if (info.next >= info.size || info.next <= pos) {
          message.value = "已搜索至文件末尾";
          return;
        }
        pos = info.next;
        message.value = "已搜索至字节 " + pos;
        continue;
      }
      message.value = info.found != null ? "命中字节 " + info.found : "";
      at.value = offset.value = info.start;
      word.value = q;
      mark.value = info.found ?? -1;
      text.value = scrub(info.text);
      split.value = -1;
      if (info.found != null && q) {
        // 远端偏移按字节计，先换算到原文位置。脱敏后不尝试还原被遮盖的命中。
        const bytes = new TextEncoder().encode(info.text);
        const target = info.found - info.start;
        let index = -1;
        for (let i = Math.max(0, target - 4); i <= target + 6; i++) {
          const n = new TextDecoder().decode(bytes.slice(0, i)).length;
          if (info.text.startsWith(q, n) && text.value.startsWith(q, n)) {
            index = n;
            break;
          }
        }
        split.value = index;
        await nextTick();
        if (token === serial) hit.value?.scrollIntoView({ block: "center" });
      }
      return;
    } while (serial === token);
  } catch (e) {
    if (serial === token) message.value = scrub(String(e));
  } finally {
    if (serial === token) busy.value = false;
  }
}
void load(0);
</script>
<template>
  <AModal
    open
    :title="'分段只读 · ' + scrub(name)"
    width="85vw"
    :footer="null"
    @cancel="emit('close')"
  >
    <div class="op-line">
      <button
        :disabled="busy || !offset"
        @click="load(Math.max(0, offset - 65536))"
      >
        上段
      </button>
      <input
        class="op-text"
        type="number"
        min="0"
        :max="size"
        v-model.number="at"
        aria-label="字节偏移"
      /><button :disabled="busy" @click="load(at)">跳转</button>
      <button
        :disabled="busy || offset + 65536 >= size"
        @click="load(offset + 65536)"
      >
        下段
      </button>
      <button :disabled="busy" @click="load(Math.max(0, size - 65536))">
        末尾
      </button>
      <input class="op-text" v-model="term" placeholder="从当前段查找" /><button
        v-if="busy"
        @click="stop"
      >
        停止</button
      ><button
        v-else
        :disabled="!term"
        @click="load(mark >= 0 && term === word ? mark + 1 : offset, term)"
      >
        下一个
      </button>
    </div>
    <small>{{ offset }} / {{ size }} 字节 · {{ message }}</small>
    <pre
      :key="offset"
      class="segment"
    ><template v-if="split>=0">{{text.slice(0,split)}}<mark ref="hit">{{text.slice(split,split+word.length)}}</mark>{{text.slice(split+word.length)}}</template><template v-else>{{text}}</template></pre>
  </AModal>
</template>
<style scoped>
.segment {
  height: 60vh;
  overflow: auto;
  background: var(--surface);
  padding: var(--pad);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}
</style>
