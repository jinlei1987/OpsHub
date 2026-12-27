<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { ChevronDown, ChevronRight, Folder, KeyRound } from "lucide-vue-next";
import { mask } from "../api/privacy";
const props = withDefaults(
  defineProps<{
    items: string[];
    prefix?: string;
    active: string;
    search: boolean;
    depth?: number;
  }>(),
  { prefix: "", depth: 0 },
);
const emit = defineEmits<{
  select: [key: string];
  menu: [event: MouseEvent, key: string];
}>();
const open = ref(new Set<string>()),
  limit = ref(200);
watch(
  () => props.search,
  () => {
    limit.value = 200;
    open.value.clear();
  },
);
const nodes = computed(() => {
  const groups = new Map<string, string[]>(),
    leaves: string[] = [];
  for (const key of props.items) {
    const end = props.depth < 8 ? key.indexOf(":", props.prefix.length) : -1;
    if (end < 0 || end === key.length - 1) {
      leaves.push(key);
      continue;
    }
    const base = key.slice(0, end + 1);
    if (!groups.has(base)) groups.set(base, []);
    groups.get(base)!.push(key);
  }
  return [
    ...Array.from(groups, ([key, items]) => ({ key, items })),
    ...leaves.map((key) => ({ key, items: null })),
  ];
});
function expanded(key: string) {
  return props.search ? !open.value.has(key) : open.value.has(key);
}
</script>
<template>
  <div class="key-level">
    <template
      v-for="node in nodes.slice(0, limit)"
      :key="(node.items ? 'folder' : 'key') + node.key"
    >
      <template v-if="node.items">
        <button
          :aria-expanded="expanded(node.key)"
          :title="mask(node.key)"
          @click="
            open.has(node.key) ? open.delete(node.key) : open.add(node.key)
          "
        >
          <component
            :is="expanded(node.key) ? ChevronDown : ChevronRight"
          /><Folder /><span>{{ mask(node.key.slice(prefix.length)) }}</span
          ><small>{{ node.items.length }}</small>
        </button>
        <RedisTree
          v-if="expanded(node.key)"
          :items="node.items"
          :prefix="node.key"
          :active="active"
          :depth="depth + 1"
          :search="search"
          @select="emit('select', $event)"
          @menu="(e, k) => emit('menu', e, k)"
        />
      </template>
      <button
        v-else
        :title="'预览 ' + mask(node.key)"
        :class="{ chosen: active === node.key }"
        @click="emit('select', node.key)"
        @contextmenu.stop.prevent="emit('menu', $event, node.key)"
      >
        <KeyRound /><span>{{ mask(node.key.slice(prefix.length)) }}</span>
      </button>
    </template>
    <button v-if="nodes.length > limit" @click="limit += 200">
      加载更多键…
    </button>
  </div>
</template>
<style scoped>
.key-level .key-level {
  margin-left: var(--tree-step);
}
small {
  margin-left: auto;
  color: var(--secondary);
}
</style>
