<script>
  export let title = 'fallback';
</script>

<div class="card">
  <slot name="head">{title}</slot>
  <slot>no content</slot>
</div>
