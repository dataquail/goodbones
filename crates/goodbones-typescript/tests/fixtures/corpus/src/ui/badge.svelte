<script context="module" lang="ts">
  export const prerender = true;
  import { one } from "../lib/index.js";
</script>

<script lang="ts">
  import { two } from "@lib";
  import type { Util } from "../lib/util.js";
  export let label: string;
  const run = () => format(label);
</script>

<!-- <script>import { commented } from "@corpus/commented";</script> -->
<span class="badge" on:click={() => clicked()}>{label} {one} 😀</span>
<style>
  span { color: red; }
</style>
