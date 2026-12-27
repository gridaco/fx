import Link from "next/link";
import { ArrowRight } from "lucide-react";
import { site } from "../../site.config";
import { GettingStarted } from "../components/getting-started";
import { LandingReel } from "../components/landing-reel";
import { LandingMotion } from "../components/landing-motion";
import { LandingWorld } from "../components/landing-world";
import { fx_description, pageMetadata } from "../lib/metadata";
import { coverRecording, workflowCover } from "../lib/showcases/covers";
import { workflows } from "../lib/workflows";

export const metadata = pageMetadata("Grida FX — Grida", fx_description);

const software = {
  "@context": "https://schema.org",
  "@type": "SoftwareSourceCode",
  name: "Grida FX",
  description: fx_description,
  url: site.url,
  codeRepository: site.repository_url,
  programmingLanguage: ["Rust", "Python", "TypeScript"],
  license: "https://www.apache.org/licenses/LICENSE-2.0",
  author: { "@type": "Organization", name: "Grida", url: site.origin },
  isPartOf: { "@type": "WebSite", name: "Grida", url: site.origin },
};

const reel = workflows.map(workflow => ({
  slug: workflow.slug,
  title: workflow.title,
  media: workflowCover(workflow.slug),
  recording: coverRecording(workflow.slug),
}));

export default function HomePage() {
  return <LandingMotion className="-mt-[68px] flex flex-1 flex-col xl:-mt-[100px]">
    <script type="application/ld+json" dangerouslySetInnerHTML={{ __html: JSON.stringify(software).replace(/</g, "\\u003c") }} />
    <LandingWorld>
      <h1 className="text-[clamp(3.25rem,8vw,7rem)] leading-none font-semibold tracking-[-0.055em] text-balance">Go with the flow.</h1>
      <p className="mx-auto mt-5 max-w-xs text-base leading-7 text-balance sm:max-w-none sm:text-lg">Reusable workflows for images, audio, and more.</p>
      <a href="#start" className="mt-6 inline-flex h-11 items-center rounded-full bg-primary px-6 text-sm font-medium text-white transition-colors hover:bg-primary/90 motion-reduce:transition-none">Get started</a>
    </LandingWorld>

    <section aria-labelledby="made-title" className="fx-site-container grid grid-cols-1 gap-8 pt-24 md:gap-12 md:pt-36">
      <div className="flex flex-wrap items-end justify-between gap-x-8 gap-y-4">
        <h2 id="made-title" className="text-4xl leading-[1.05] font-semibold tracking-[-0.05em] text-balance sm:text-5xl">See how each one was made.</h2>
        <Link href="/workflows" className="inline-flex items-center gap-1.5 pb-1 text-sm font-medium">
          All workflows <ArrowRight size={14} aria-hidden="true" />
        </Link>
      </div>
      <LandingReel items={reel} />
    </section>

    <section id="start" aria-labelledby="start-title" className="fx-site-container py-28 text-center md:py-44">
      <h2 id="start-title" className="text-5xl leading-none font-semibold tracking-[-0.055em] sm:text-7xl">Make your own.</h2>
      <div className="mx-auto mt-10 max-w-xs"><GettingStarted /></div>
    </section>
  </LandingMotion>;
}
