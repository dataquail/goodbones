<svelte:head>
  <title>{title}</title>
  <script type="application/ld+json">{"@context": "https://schema.org"}</script>
  {@html `<script>import "@corpus/written";</${"script"}>`}
</svelte:head>

<p title="<script>" class:odd={/['"}]/.test(title)}>{(total) / 2} of {total / 2}</p>
{#if title}
  <script>import { inert } from "@corpus/inert";</script>
{/if}

<script
  lang="ts"
  generics="
    Row extends Record<string, unknown>,
    Key extends keyof Row
  "
>
  import { one } from "../lib/index.js";
  let { title, total }: { title: string; total: number } = $props();
  one(title);
</script>

<style>
  /* <script> */
  p { color: red; }
</style>
