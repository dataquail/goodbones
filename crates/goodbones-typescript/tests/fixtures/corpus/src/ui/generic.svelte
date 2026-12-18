<script lang="ts" generics="T extends Record<string, unknown>">
  import { one } from "../lib/index.js";
  export let item: T;
</script>
<p>{item}</p>
