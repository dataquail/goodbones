const billingRoutes = (billing) => [
  { method: "POST", path: "/orgs/{orgId}/billing/subscriptions", handler: proxyToNest() },
  {
    method: "DELETE",
    path: "/orgs/{orgId}/billing/subscriptions/current",
    handler: (request) => billing.cancel(request.params.orgId),
  },
  { method: "POST", path: "/webhooks/stripe", handler: proxyToNest() },
];
