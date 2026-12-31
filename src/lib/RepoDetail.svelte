<script lang="ts">
  import Columns, { type Column } from "./Columns.svelte";
  import Figures, { type Figure } from "./Figures.svelte";
  import LineChart from "./LineChart.svelte";
  import ReleaseList from "./ReleaseList.svelte";
  import RepoCard from "./RepoCard.svelte";
  import { open } from "./api";
  import { addDays, num, plural, shortDate } from "./format";
  import { repoName } from "./kinds";
  import { narrow, watcher } from "./state.svelte";
  import type { RepoDetail } from "./types";

  let { detail }: { detail: RepoDetail } = $props();

  const repo = $derived(detail.repo);
  const name = $derived(repoName(repo.name, watcher.login));

  const figures = $derived.by((): Figure[] => [
    { label: "Stars", value: repo.stars, change: repo.stars_30d, period: "in 30 days", net: true },
    { label: "Forks", value: repo.forks },
    { label: "Watchers", value: repo.watchers },
    { label: "Open issues", value: repo.open_issues },
    { label: "Open PRs", value: repo.open_prs },
    ...(repo.release_count ? [{ label: "Downloads", value: repo.downloads }] : []),
  ]);

  const views = $derived(
    detail.traffic.map(
      (d): Column => ({
        date: d.date,
        value: d.views,
        note: `${plural(d.view_uniques, "visitor")}`,
      }),
    ),
  );
  const clones = $derived(
    detail.traffic.map(
      (d): Column => ({
        date: d.date,
        value: d.clones,
        note: `${plural(d.clone_uniques, "person", "people")}`,
      }),
    ),
  );
  const hasTraffic = $derived(detail.traffic.some((d) => d.views > 0 || d.clones > 0));

  /** The day of the reading on show. The newest is shown until another is chosen. */
  let chosen = $state<string | null>(null);
  const reading = $derived(detail.sources.find((s) => s.date === chosen) ?? detail.sources.at(0));
  const topReferrer = $derived(Math.max(1, ...(reading?.referrers ?? []).map((r) => r.count)));
  const topPage = $derived(Math.max(1, ...(reading?.pages ?? []).map((p) => p.count)));

  /** GitHub counts traffic by UTC day, so the newest reading is current if made today or yesterday. */
  function span(date: string): string {
    const yesterday = addDays(new Date().toISOString().slice(0, 10), -1);
    const current = date === detail.sources.at(0)?.date && date >= yesterday;
    return current ? "Last 14 days" : `14 days to ${shortDate(date)}`;
  }

  /** A page's address within the repository. */
  function pageName(path: string): string {
    const root = `/${repo.name}`.toLowerCase();
    const rest = path.toLowerCase().startsWith(root) ? path.slice(root.length) : path;
    return rest === "" || rest === "/" ? "Front page" : rest;
  }

  function showActivity() {
    watcher.setRepoFilter({ id: repo.id, name });
    if (narrow.current) watcher.go("activity");
  }
</script>

{#if watcher.card}<RepoCard {detail} />{/if}

<nav>
  <button class="btn quiet" onclick={() => watcher.closeRepo()}>
    <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
      <path d="M9.5 3.5 5 8l4.5 4.5" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
    </svg>
    All repositories
  </button>
</nav>

<section class="panel">
  <header class="title">
    <div>
      <h1>{name}</h1>
      {#if repo.description}<p class="about selectable">{repo.description}</p>{/if}
    </div>
    <div class="actions">
      <button class="btn" onclick={() => (watcher.card = true)}>Make a card</button>
      <button class="btn" onclick={showActivity}>Show in activity list</button>
      <button class="btn" onclick={() => open(repo.url)}>Open on GitHub</button>
    </div>
  </header>
  <Figures {figures} />
</section>

<section class="panel">
  <header><h2>Stars over time</h2></header>
  {#if repo.stars > 0}
    <LineChart points={detail.star_series} unit={["star", "stars"]} color="var(--k-star)" height={190} />
  {:else}
    <p class="muted">No stars yet. The first one will show up in the activity list.</p>
  {/if}
</section>

{#if repo.release_count}
  <section class="panel">
    <header>
      <h2>Releases</h2>
      <p class="muted">{plural(repo.downloads, "download")} across {plural(detail.releases.length, "release")}</p>
    </header>
    <ReleaseList releases={detail.releases} />
  </section>
{/if}

<section class="panel">
  <header>
    <h2>Visitors</h2>
    <p class="muted">GitHub keeps 14 days of traffic. Birdfeeder keeps every day it sees.</p>
  </header>
  {#if hasTraffic}
    <div class="pair">
      <div>
        <h3>Page views per day</h3>
        <Columns data={views} unit={["view", "views"]} />
      </div>
      <div>
        <h3>Clones per day</h3>
        <Columns
          data={clones}
          unit={["clone", "clones"]}
          color="color-mix(in srgb, var(--ink-3) 55%, var(--cell))"
        />
      </div>
    </div>
  {:else if repo.views.length}
    <p class="muted">No views or clones in the last 14 days.</p>
  {:else}
    <p class="muted">
      Traffic has not been read for this repository yet. It needs push access, and traffic tracking
      to be on in Settings.
    </p>
  {/if}
  {#if reading}
    <div class="sources">
      <h3>Where visitors came from</h3>
      {#if detail.sources.length > 1}
        <select
          class="field"
          aria-label="Fortnight"
          value={reading.date}
          onchange={(e) => (chosen = e.currentTarget.value)}
        >
          {#each detail.sources as s (s.date)}
            <option value={s.date}>{span(s.date)}</option>
          {/each}
        </select>
      {:else}
        <span class="muted">{span(reading.date)}</span>
      {/if}
    </div>
    {#if reading.referrers.length}
      <ul class="shares">
        {#each reading.referrers as r (r.referrer)}
          <li>
            <span class="selectable">{r.referrer}</span>
            <span class="track" aria-hidden="true">
              <span class="fill" style:width="{(r.count / topReferrer) * 100}%"></span>
            </span>
            <span>{num(r.count)}</span>
            <span class="muted">{plural(r.uniques, "visitor")}</span>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="muted">GitHub listed no referrers for these two weeks.</p>
    {/if}
    {#if reading.pages.length}
      <h3 class="spaced">What they opened</h3>
      <ul class="shares pages">
        {#each reading.pages as p (p.path)}
          <li>
            <span class="selectable" title={p.title}>{pageName(p.path)}</span>
            <span class="track" aria-hidden="true">
              <span class="fill" style:width="{(p.count / topPage) * 100}%"></span>
            </span>
            <span>{num(p.count)}</span>
            <span class="muted">{plural(p.uniques, "visitor")}</span>
          </li>
        {/each}
      </ul>
    {/if}
  {/if}
</section>

<style>
  nav {
    margin: -6px 0 -6px -8px;
  }

  .panel {
    padding: 18px 20px;
  }

  .title {
    align-items: flex-start;
    margin-bottom: 18px;
  }

  h1 {
    font-size: var(--fs-xl);
    font-weight: 680;
    font-stretch: 118%;
    line-height: 1.2;
    letter-spacing: -0.01em;
    overflow-wrap: anywhere;
  }

  .about {
    margin-top: 4px;
    max-width: 68ch;
    color: var(--ink-2);
  }

  .actions {
    display: flex;
    flex: none;
    gap: 8px;
  }

  .panel :global(.clip) {
    margin: 0 -16px;
  }

  header {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: 12px;
  }

  header p {
    font-size: var(--fs-sm);
  }

  h3 {
    margin-bottom: 8px;
    color: var(--ink-2);
    font-size: var(--fs-sm);
    font-weight: 550;
  }

  .sources {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin: 18px 0 8px;
    font-size: var(--fs-sm);
  }

  .sources h3 {
    margin: 0;
  }

  h3.spaced {
    margin-top: 18px;
  }

  .pair {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
    gap: 20px 28px;
  }

  .shares {
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-row);
  }

  .shares li {
    display: grid;
    grid-template-columns: minmax(120px, 22ch) 1fr 6ch 11ch;
    align-items: center;
    gap: 12px;
    padding: 4px 0;
  }

  .pages li {
    grid-template-columns: minmax(120px, 34ch) 1fr 6ch 11ch;
  }

  .shares li > :first-child {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .shares li > :nth-child(n + 3) {
    text-align: right;
    white-space: nowrap;
  }

  .track {
    height: 8px;
  }

  .fill {
    display: block;
    min-width: 2px;
    height: 100%;
    border-radius: 0 4px 4px 0;
    background: var(--ink-3);
  }

  @media (max-width: 620px) {
    .title {
      flex-direction: column;
    }
  }

  @media (max-width: 600px) {
    .panel {
      padding: 16px;
    }

    .actions {
      flex-wrap: wrap;
      width: 100%;
    }

    .actions .btn {
      flex: 1;
      justify-content: center;
    }

    header {
      flex-wrap: wrap;
    }

    /* The bar and the count keep their place; unique visitors are left out. */
    .shares li {
      grid-template-columns: minmax(0, 1fr) 28% 6ch;
    }

    .shares li > :nth-child(4) {
      display: none;
    }
  }
</style>
